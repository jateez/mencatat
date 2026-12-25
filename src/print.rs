//! Printing through the standard Windows print dialog and GDI, laid out like
//! Notepad: 0.75" side margins, 1" top and bottom, the file name as header and
//! "Page N" as footer, long lines wrapped at word boundaries.

pub struct PrintJob {
    pub title: String,
    pub lines: Vec<String>,
    pub font: String,
    pub size_pt: f32,
    /// Owner window for the dialog (HWND as an integer), 0 for none.
    pub owner: isize,
}

pub enum Outcome {
    Printed { pages: usize },
    Cancelled,
}

/// Splits `line` into pieces that each fit `fits` (which says how many leading
/// chars fit), breaking after the last space when possible. Never returns an
/// empty list; an empty line yields one empty piece.
pub fn wrap_by<F: FnMut(&[char]) -> usize>(line: &str, mut fits: F) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut rest = &chars[..];
    while !rest.is_empty() {
        let n = fits(rest).clamp(1, rest.len());
        let cut = if n < rest.len() {
            match rest[..n].iter().rposition(|c| *c == ' ') {
                Some(sp) if sp > 0 => sp + 1,
                _ => n,
            }
        } else {
            n
        };
        out.push(rest[..cut].iter().collect());
        rest = &rest[cut..];
    }
    out
}

/// Tabs become spaces to the next multiple of four, as on screen.
fn expand_tabs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for ch in line.chars() {
        if ch == '\t' {
            let n = 4 - col % 4;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else if ch.is_control() {
            out.push(' ');
            col += 1;
        } else {
            out.push(ch);
            col += 1;
        }
    }
    out
}

/// Shows the print dialog and prints. Blocks until the dialog closes and the
/// job is spooled, so call it off the UI thread.
#[cfg(windows)]
pub fn run(job: PrintJob) -> Result<Outcome, String> {
    use windows::Win32::Foundation::{GlobalFree, HWND, SIZE};
    use windows::Win32::Graphics::Gdi::{
        CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DEFAULT_QUALITY, DeleteDC, DeleteObject,
        FW_NORMAL, GetDeviceCaps, GetTextExtentExPointW, GetTextMetricsW, HGDIOBJ, HORZRES,
        LOGPIXELSX, LOGPIXELSY, OUT_DEFAULT_PRECIS, SelectObject, TEXTMETRICW, TextOutW, VERTRES,
    };
    use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Controls::Dialogs::{
        PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW,
        PrintDlgW,
    };
    use windows::core::{HSTRING, PCWSTR};

    // this runs on its own thread; printer driver dialogs expect a COM apartment
    struct Com(bool);
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _com = Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok());

    unsafe {
        let mut pd = PRINTDLGW {
            lStructSize: std::mem::size_of::<PRINTDLGW>() as u32,
            hwndOwner: HWND(job.owner as *mut _),
            Flags: PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE,
            nFromPage: 1,
            nToPage: 1,
            nMinPage: 1,
            nMaxPage: 9999,
            nCopies: 1,
            ..Default::default()
        };
        let ok = PrintDlgW(&mut pd).as_bool();
        let free_globals = |pd: &PRINTDLGW| {
            if !pd.hDevMode.is_invalid() {
                let _ = GlobalFree(Some(pd.hDevMode));
            }
            if !pd.hDevNames.is_invalid() {
                let _ = GlobalFree(Some(pd.hDevNames));
            }
        };
        if !ok || pd.hDC.is_invalid() {
            free_globals(&pd);
            return Ok(Outcome::Cancelled);
        }
        let hdc = pd.hDC;
        let range = if (pd.Flags & PD_PAGENUMS).0 != 0 {
            (pd.nFromPage as usize, pd.nToPage as usize)
        } else {
            (1, usize::MAX)
        };

        let dpi_x = GetDeviceCaps(Some(hdc), LOGPIXELSX);
        let dpi_y = GetDeviceCaps(Some(hdc), LOGPIXELSY);
        let (page_w, page_h) = (
            GetDeviceCaps(Some(hdc), HORZRES),
            GetDeviceCaps(Some(hdc), VERTRES),
        );
        let (mx, my) = (dpi_x * 3 / 4, dpi_y);
        let height = -((job.size_pt * dpi_y as f32 / 72.0).round() as i32);
        let face = HSTRING::from(job.font.as_str());
        let font = CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            DEFAULT_QUALITY,
            0,
            &face,
        );
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut tm);
        let line_h = (tm.tmHeight + tm.tmExternalLeading).max(1);
        let text_w = (page_w - 2 * mx).max(dpi_x);
        let body_top = my;
        let body_bottom = page_h - my;
        let per_page = (((body_bottom - body_top) / line_h).max(1)) as usize;

        // measure with the printer font so wrapping matches the output exactly
        let fits = |chars: &[char]| -> usize {
            let wide: Vec<u16> = chars.iter().collect::<String>().encode_utf16().collect();
            let mut fit = 0i32;
            let mut size = SIZE::default();
            let _ = GetTextExtentExPointW(
                hdc,
                PCWSTR(wide.as_ptr()),
                wide.len() as i32,
                text_w,
                Some(&mut fit),
                None,
                &mut size,
            );
            // `fit` counts UTF-16 units; convert back to chars
            let mut units = 0usize;
            let mut n = 0usize;
            for c in chars {
                units += c.len_utf16();
                if units > fit as usize {
                    break;
                }
                n += 1;
            }
            n
        };
        let rows: Vec<String> = job
            .lines
            .iter()
            .flat_map(|l| wrap_by(&expand_tabs(l), fits))
            .collect();
        let total_pages = rows.len().div_ceil(per_page).max(1);

        let doc_name = HSTRING::from(job.title.as_str());
        let di = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(doc_name.as_ptr()),
            ..Default::default()
        };
        let cleanup = |hdc| {
            SelectObject(hdc, old);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(hdc);
        };
        if StartDocW(hdc, &di) <= 0 {
            cleanup(hdc);
            free_globals(&pd);
            return Err("could not start the print job".into());
        }
        let centered = |text: &str, y: i32| {
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut size = SIZE::default();
            let _ = GetTextExtentExPointW(
                hdc,
                PCWSTR(wide.as_ptr()),
                wide.len() as i32,
                0,
                None,
                None,
                &mut size,
            );
            let _ = TextOutW(hdc, ((page_w - size.cx) / 2).max(mx), y, &wide);
        };
        let mut printed = 0;
        for page in 1..=total_pages {
            if page < range.0 || page > range.1 {
                continue;
            }
            if StartPage(hdc) <= 0 {
                AbortDoc(hdc);
                cleanup(hdc);
                free_globals(&pd);
                return Err("the printer rejected a page".into());
            }
            centered(&job.title, my / 2 - line_h / 2);
            let first = (page - 1) * per_page;
            for (i, row) in rows.iter().skip(first).take(per_page).enumerate() {
                let wide: Vec<u16> = row.encode_utf16().collect();
                let _ = TextOutW(hdc, mx, body_top + i as i32 * line_h, &wide);
            }
            centered(&format!("Page {page}"), page_h - my / 2 - line_h / 2);
            EndPage(hdc);
            printed += 1;
        }
        EndDoc(hdc);
        cleanup(hdc);
        free_globals(&pd);
        Ok(Outcome::Printed { pages: printed })
    }
}

#[cfg(not(windows))]
pub fn run(_job: PrintJob) -> Result<Outcome, String> {
    Err("printing is only supported on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_after_spaces_and_keeps_empty_lines() {
        let ten = |c: &[char]| c.len().min(10);
        assert_eq!(
            wrap_by("hello world again", ten),
            vec!["hello ", "world ", "again"]
        );
        assert_eq!(wrap_by("abcdefghijklmno", ten), vec!["abcdefghij", "klmno"]);
        assert_eq!(wrap_by("", ten), vec![""]);
        assert_eq!(expand_tabs("a\tb"), "a   b");
    }
}
