//! Windows printing through the standard driver (GDI). Unverified against real hardware.
//!
//! Design: the operator sets the printer's default preferences once (borderless, photo paper,
//! 10x15). We start from those saved preferences (DocumentPropertiesW), only override paper
//! size when the spec asks for it, and stretch the already-composed JPEG over the physical page
//! plus a bleed so no white edge survives small feed errors. Copies are emitted as N pages of a
//! single document (dmCopies is left at 1) so drivers that ignore dmCopies behave the same.

use std::ffi::c_void;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Printing::*;
use windows::Win32::Storage::Xps::{EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};

use super::geometry::{place_image, wants_landscape};
use super::status::status_from_flags;
use super::{JobHandle, PaperSpec, PrintError, PrintOptions, PrinterBackend, PrinterInfo, PrinterStatus};

pub struct WindowsGdiBackend;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn transient(what: &str, e: impl std::fmt::Display) -> PrintError {
    PrintError::Transient(format!("{what}: {e}"))
}

/// Calls a two-phase "query size, then fill" Win32 API and returns an 8-byte aligned buffer.
fn fill_buffer(mut call: impl FnMut(Option<&mut [u8]>, &mut u32) -> windows::core::Result<()>) -> Result<(Vec<u64>, u32), windows::core::Error> {
    let mut needed = 0u32;
    // First call is expected to fail with ERROR_INSUFFICIENT_BUFFER and set `needed`.
    let _ = call(None, &mut needed);
    if needed == 0 {
        return Ok((Vec::new(), 0));
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let bytes = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8) };
    call(Some(&mut bytes[..needed as usize]), &mut needed)?;
    Ok((buf, needed))
}

struct PrinterHandle(PRINTER_HANDLE);
impl PrinterHandle {
    fn open(name: &str) -> Result<Self, PrintError> {
        let w = wide(name);
        let mut h = PRINTER_HANDLE::default();
        unsafe { OpenPrinterW(PCWSTR(w.as_ptr()), &mut h, None) }.map_err(|e| PrintError::Permanent(format!("cannot open printer '{name}': {e}")))?;
        Ok(Self(h))
    }
}
impl Drop for PrinterHandle {
    fn drop(&mut self) {
        let _ = unsafe { ClosePrinter(self.0) };
    }
}

impl PrinterBackend for WindowsGdiBackend {
    fn list_printers(&self) -> Result<Vec<PrinterInfo>, PrintError> {
        let default = default_printer_name();
        let mut returned = 0u32;
        let (buf, _) = fill_buffer(|b, needed| unsafe {
            EnumPrintersW(PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS, PCWSTR::null(), 2, b, needed, &mut returned)
        })
        .map_err(|e| transient("EnumPrinters", e))?;
        let infos = buf.as_ptr() as *const PRINTER_INFO_2W;
        let mut out = Vec::new();
        for i in 0..returned as usize {
            let info = unsafe { &*infos.add(i) };
            let name = unsafe { info.pPrinterName.to_string() }.unwrap_or_default();
            let status = status_from_flags(info.Status, info.Attributes, 0);
            out.push(PrinterInfo { is_default: default.as_deref() == Some(name.as_str()), name, status });
        }
        Ok(out)
    }

    fn printer_status(&self, name: &str) -> Result<PrinterStatus, PrintError> {
        let h = PrinterHandle::open(name)?;
        let (buf, _) = fill_buffer(|b, needed| unsafe { GetPrinterW(h.0, 2, b, needed) }).map_err(|e| transient("GetPrinter", e))?;
        if buf.is_empty() {
            return Ok(PrinterStatus::Unknown);
        }
        let info = unsafe { &*(buf.as_ptr() as *const PRINTER_INFO_2W) };
        let mut job_flags = 0u32;
        if info.cJobs > 0 {
            let mut returned = 0u32;
            if let Ok((jb, _)) = fill_buffer(|b, needed| unsafe { EnumJobsW(h.0, 0, info.cJobs, 1, b, needed, &mut returned) }) {
                let jobs = jb.as_ptr() as *const JOB_INFO_1W;
                for i in 0..returned as usize {
                    job_flags |= unsafe { (*jobs.add(i)).Status };
                }
            }
        }
        Ok(status_from_flags(info.Status, info.Attributes, job_flags))
    }

    fn print_image(&self, name: &str, jpeg: &[u8], options: &PrintOptions) -> Result<JobHandle, PrintError> {
        let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).map_err(|e| PrintError::Permanent(format!("cannot decode image: {e}")))?;
        let landscape = wants_landscape(options.orientation, img.width(), img.height());
        let dm = build_devmode(name, options, landscape)?;
        let (dev, hdc) = {
            let w = wide(name);
            let hdc = unsafe { CreateDCW(PCWSTR::null(), PCWSTR(w.as_ptr()), PCWSTR::null(), Some(dm.as_ptr() as *const DEVMODEW)) };
            if hdc.is_invalid() {
                return Err(transient("CreateDC", "device context unavailable"));
            }
            (w, hdc)
        };
        let _ = dev;
        let result = (|| {
            let page = (unsafe { GetDeviceCaps(Some(hdc), PHYSICALWIDTH) }, unsafe { GetDeviceCaps(Some(hdc), PHYSICALHEIGHT) });
            let origin = (-unsafe { GetDeviceCaps(Some(hdc), PHYSICALOFFSETX) }, -unsafe { GetDeviceCaps(Some(hdc), PHYSICALOFFSETY) });
            let placement = place_image((img.width(), img.height()), page, origin, options.overscan_pct, &options.calibration);
            // Crop in memory: StretchDIBits' source origin is ambiguous for top-down DIBs.
            let (s, d) = (placement.src, placement.dest);
            let rgb = img.crop_imm(s.x.max(0) as u32, s.y.max(0) as u32, s.w.max(1) as u32, s.h.max(1) as u32).to_rgb8();
            let (w, h) = (rgb.width() as i32, rgb.height() as i32);
            let stride = ((w * 3 + 3) / 4 * 4) as usize;
            let mut bgr = vec![0u8; stride * h as usize];
            for (y, row) in rgb.rows().enumerate() {
                for (x, px) in row.enumerate() {
                    let o = y * stride + x * 3;
                    bgr[o] = px[2];
                    bgr[o + 1] = px[1];
                    bgr[o + 2] = px[0];
                }
            }
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let name_w = wide("Cabina");
            let doc = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: PCWSTR(name_w.as_ptr()), ..Default::default() };
            let job = unsafe { StartDocW(hdc, &doc) };
            if job <= 0 {
                return Err(transient("StartDoc", "failed to start document"));
            }
            for _ in 0..options.copies.max(1) {
                if unsafe { StartPage(hdc) } <= 0 {
                    unsafe { windows::Win32::Storage::Xps::AbortDoc(hdc) };
                    return Err(transient("StartPage", "failed"));
                }
                unsafe {
                    SetStretchBltMode(hdc, HALFTONE);
                    let _ = SetBrushOrgEx(hdc, 0, 0, None);
                    let ok = StretchDIBits(hdc, d.x, d.y, d.w, d.h, 0, 0, w, h, Some(bgr.as_ptr() as *const c_void), &bmi, DIB_RGB_COLORS, SRCCOPY);
                    if ok == 0 || ok == GDI_ERROR {
                        windows::Win32::Storage::Xps::AbortDoc(hdc);
                        return Err(transient("StretchDIBits", "draw failed"));
                    }
                    EndPage(hdc);
                }
            }
            unsafe { EndDoc(hdc) };
            Ok(JobHandle(job.to_string()))
        })();
        let _ = unsafe { DeleteDC(hdc) };
        result
    }
}

fn default_printer_name() -> Option<String> {
    let mut len = 0u32;
    unsafe { let _ = GetDefaultPrinterW(None, &mut len); }
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    if !unsafe { GetDefaultPrinterW(Some(PWSTR(buf.as_mut_ptr())), &mut len) }.as_bool() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]))
}

/// Starts from the printer's saved preferences so driver-private settings (borderless, quality)
/// survive; only fields we explicitly want are overridden.
fn build_devmode(name: &str, options: &PrintOptions, landscape: bool) -> Result<Vec<u64>, PrintError> {
    let h = PrinterHandle::open(name)?;
    let w = wide(name);
    let size = unsafe { DocumentPropertiesW(None, h.0, PCWSTR(w.as_ptr()), None, None, 0) };
    if size <= 0 {
        return Err(transient("DocumentProperties", "cannot size DEVMODE"));
    }
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    let dm = buf.as_mut_ptr() as *mut DEVMODEW;
    let r = unsafe { DocumentPropertiesW(None, h.0, PCWSTR(w.as_ptr()), Some(dm), None, DM_OUT_BUFFER.0) };
    if r < 0 {
        return Err(transient("DocumentProperties", "cannot read preferences"));
    }
    let dm = unsafe { &mut *dm };
    dm.dmFields |= DM_ORIENTATION | DM_COPIES;
    unsafe {
        dm.Anonymous1.Anonymous1.dmOrientation = if landscape { DMORIENT_LANDSCAPE as i16 } else { DMORIENT_PORTRAIT as i16 };
        dm.Anonymous1.Anonymous1.dmCopies = 1;
    }
    match options.paper {
        PaperSpec::Driver => {}
        PaperSpec::A6 => {
            dm.dmFields |= DM_PAPERSIZE;
            unsafe { dm.Anonymous1.Anonymous1.dmPaperSize = DMPAPER_A6 as i16 };
        }
        other => {
            if let Some((wmm, hmm)) = other.size_mm() {
                dm.dmFields |= DM_PAPERSIZE | DM_PAPERWIDTH | DM_PAPERLENGTH;
                unsafe {
                    dm.Anonymous1.Anonymous1.dmPaperSize = DMPAPER_USER as i16;
                    dm.Anonymous1.Anonymous1.dmPaperWidth = (wmm * 10.0).round() as i16;
                    dm.Anonymous1.Anonymous1.dmPaperLength = (hmm * 10.0).round() as i16;
                }
            }
        }
    }
    let _ = HANDLE::default();
    Ok(buf)
}
