//! Minimal CSV writer tuned for Excel: UTF-8 BOM (so accents survive), CRLF rows, RFC 4180
//! quoting, and a guard against spreadsheet formula injection in free-text cells.

use std::io::{self, Write};

pub const BOM: &str = "\u{feff}";

pub enum Cell {
    /// Free text: neutralized if a spreadsheet would read it as a formula.
    Text(String),
    /// Numbers and fixed vocabulary, written as is (still quoted if needed).
    Plain(String),
}

/// RFC 4180: quote when the field has a comma, quote, CR or LF; double inner quotes.
pub fn escape_field(raw: &str) -> String {
    if raw.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw.to_string()
    }
}

/// Prefixes an apostrophe when the text starts with a formula trigger (`=`, `+`, `-`, `@`, tab, CR).
pub fn guard_formula(raw: &str) -> String {
    if raw.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{raw}") } else { raw.to_string() }
}

impl Cell {
    fn render(&self) -> String {
        match self {
            Cell::Text(s) => escape_field(&guard_formula(s)),
            Cell::Plain(s) => escape_field(s),
        }
    }
}

pub struct CsvWriter<W: Write> {
    out: W,
}

impl<W: Write> CsvWriter<W> {
    /// Writes the BOM and the header row.
    pub fn new(mut out: W, header: &[&str]) -> io::Result<Self> {
        out.write_all(BOM.as_bytes())?;
        let mut w = Self { out };
        w.row(&header.iter().map(|h| Cell::Plain((*h).to_string())).collect::<Vec<_>>())?;
        Ok(w)
    }

    pub fn row(&mut self, cells: &[Cell]) -> io::Result<()> {
        let line = cells.iter().map(Cell::render).collect::<Vec<_>>().join(",");
        self.out.write_all(line.as_bytes())?;
        self.out.write_all(b"\r\n")
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.out.flush()?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_fields_are_untouched() {
        assert_eq!(escape_field("hola"), "hola");
        assert_eq!(escape_field(""), "");
    }

    #[test]
    fn commas_quotes_and_newlines_force_quoting_with_doubled_quotes() {
        assert_eq!(escape_field("a,b"), "\"a,b\"");
        assert_eq!(escape_field("di \"hola\""), "\"di \"\"hola\"\"\"");
        assert_eq!(escape_field("l1\nl2"), "\"l1\nl2\"");
        assert_eq!(escape_field("l1\r\nl2"), "\"l1\r\nl2\"");
    }

    #[test]
    fn formula_triggers_in_text_cells_are_neutralized_but_plain_numbers_are_not() {
        assert_eq!(Cell::Text("=SUM(A1)".into()).render(), "'=SUM(A1)");
        assert_eq!(Cell::Text("@cmd".into()).render(), "'@cmd");
        assert_eq!(Cell::Text("+1".into()).render(), "'+1");
        assert_eq!(Cell::Plain("-5".into()).render(), "-5");
        assert_eq!(Cell::Text("Boda de Ana".into()).render(), "Boda de Ana");
    }

    #[test]
    fn output_starts_with_utf8_bom_uses_crlf_and_keeps_accents() {
        let mut w = CsvWriter::new(Vec::new(), &["evento", "n"]).unwrap();
        w.row(&[Cell::Text("Fiesta de Año, \"Ñandú\"".into()), Cell::Plain("3".into())]).unwrap();
        let bytes = w.finish().unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF], "BOM so Excel detects UTF-8");
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(text, "\u{feff}evento,n\r\n\"Fiesta de Año, \"\"Ñandú\"\"\",3\r\n");
    }
}
