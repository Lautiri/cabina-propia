//! Maps Win32 PRINTER_STATUS_* / JOB_STATUS_* bit flags to a small status enum.
//! Pure on purpose: the constants are mirrored here so it is testable on any OS.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PrinterStatus {
    Ready,
    Offline,
    PaperOut,
    PaperJam,
    DoorOpen,
    LowInk,
    Error,
    Unknown,
}

impl PrinterStatus {
    /// The queue must not consume attempts while the printer needs a human.
    pub fn blocks_printing(self) -> bool {
        matches!(self, PrinterStatus::Offline | PrinterStatus::PaperOut | PrinterStatus::PaperJam | PrinterStatus::DoorOpen)
    }
}

pub mod printer_flag {
    pub const PAUSED: u32 = 0x1;
    pub const ERROR: u32 = 0x2;
    pub const PAPER_JAM: u32 = 0x8;
    pub const PAPER_OUT: u32 = 0x10;
    pub const PAPER_PROBLEM: u32 = 0x40;
    pub const OFFLINE: u32 = 0x80;
    pub const NOT_AVAILABLE: u32 = 0x1000;
    pub const TONER_LOW: u32 = 0x20000;
    pub const NO_TONER: u32 = 0x40000;
    pub const USER_INTERVENTION: u32 = 0x100000;
    pub const DOOR_OPEN: u32 = 0x400000;
    /// PRINTER_ATTRIBUTE_WORK_OFFLINE (Attributes field, not Status).
    pub const ATTR_WORK_OFFLINE: u32 = 0x400;
}

pub mod job_flag {
    pub const ERROR: u32 = 0x2;
    pub const OFFLINE: u32 = 0x20;
    pub const PAPEROUT: u32 = 0x40;
    pub const USER_INTERVENTION: u32 = 0x400;
}

/// `printer_status` and `attributes` come from PRINTER_INFO_2; `job_status` is the OR of the
/// JOB_STATUS_* of the printer's active jobs (0 when none).
pub fn status_from_flags(printer_status: u32, attributes: u32, job_status: u32) -> PrinterStatus {
    use job_flag as j;
    use printer_flag as p;
    let has = |flags: u32, bit: u32| flags & bit != 0;
    if has(printer_status, p::OFFLINE | p::NOT_AVAILABLE) || has(attributes, p::ATTR_WORK_OFFLINE) || has(job_status, j::OFFLINE) {
        PrinterStatus::Offline
    } else if has(printer_status, p::DOOR_OPEN) {
        PrinterStatus::DoorOpen
    } else if has(printer_status, p::PAPER_JAM) {
        PrinterStatus::PaperJam
    } else if has(printer_status, p::PAPER_OUT | p::PAPER_PROBLEM) || has(job_status, j::PAPEROUT) {
        PrinterStatus::PaperOut
    } else if has(printer_status, p::ERROR | p::NO_TONER | p::USER_INTERVENTION) || has(job_status, j::ERROR | j::USER_INTERVENTION) {
        PrinterStatus::Error
    } else if has(printer_status, p::TONER_LOW) {
        PrinterStatus::LowInk
    } else {
        PrinterStatus::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_flags_is_ready() {
        assert_eq!(status_from_flags(0, 0, 0), PrinterStatus::Ready);
    }

    #[test]
    fn offline_by_status_attribute_or_job() {
        assert_eq!(status_from_flags(printer_flag::OFFLINE, 0, 0), PrinterStatus::Offline);
        assert_eq!(status_from_flags(printer_flag::NOT_AVAILABLE, 0, 0), PrinterStatus::Offline);
        assert_eq!(status_from_flags(0, printer_flag::ATTR_WORK_OFFLINE, 0), PrinterStatus::Offline);
        assert_eq!(status_from_flags(0, 0, job_flag::OFFLINE), PrinterStatus::Offline);
    }

    #[test]
    fn paper_conditions() {
        assert_eq!(status_from_flags(printer_flag::PAPER_OUT, 0, 0), PrinterStatus::PaperOut);
        assert_eq!(status_from_flags(0, 0, job_flag::PAPEROUT), PrinterStatus::PaperOut);
        assert_eq!(status_from_flags(printer_flag::PAPER_JAM, 0, 0), PrinterStatus::PaperJam);
        assert_eq!(status_from_flags(printer_flag::PAPER_PROBLEM, 0, 0), PrinterStatus::PaperOut);
    }

    #[test]
    fn door_open_and_ink() {
        assert_eq!(status_from_flags(printer_flag::DOOR_OPEN, 0, 0), PrinterStatus::DoorOpen);
        assert_eq!(status_from_flags(printer_flag::TONER_LOW, 0, 0), PrinterStatus::LowInk);
        assert_eq!(status_from_flags(printer_flag::NO_TONER, 0, 0), PrinterStatus::Error);
    }

    #[test]
    fn generic_errors_and_priority() {
        assert_eq!(status_from_flags(printer_flag::ERROR, 0, 0), PrinterStatus::Error);
        assert_eq!(status_from_flags(0, 0, job_flag::ERROR), PrinterStatus::Error);
        assert_eq!(status_from_flags(printer_flag::USER_INTERVENTION, 0, 0), PrinterStatus::Error);
        // Offline wins over paper, paper-out over low ink.
        assert_eq!(status_from_flags(printer_flag::OFFLINE | printer_flag::PAPER_OUT, 0, 0), PrinterStatus::Offline);
        assert_eq!(status_from_flags(printer_flag::PAPER_OUT | printer_flag::TONER_LOW, 0, 0), PrinterStatus::PaperOut);
    }

    #[test]
    fn only_human_blockers_pause_the_queue() {
        for s in [PrinterStatus::Offline, PrinterStatus::PaperOut, PrinterStatus::PaperJam, PrinterStatus::DoorOpen] {
            assert!(s.blocks_printing());
        }
        for s in [PrinterStatus::Ready, PrinterStatus::LowInk, PrinterStatus::Error, PrinterStatus::Unknown] {
            assert!(!s.blocks_printing());
        }
    }
}
