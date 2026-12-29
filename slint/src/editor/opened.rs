// SPDX-License-Identifier: MPL-2.0
//! A presentation shown as it was opened. The window appears on the original
//! slides at once; the editable session is built on a worker and takes over
//! when it is ready. A presentation the editing model cannot hold stays open
//! for reading, and the window says why.
use super::*;
use shara2e7_core::{Slide, edit::EditableSlide};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

/// The presentation as it was opened. `slides` holds each slide as it was
/// imported, and is empty until the editable session is ready.
pub(super) struct Original {
    pub deck: Deck,
    slides: Vec<EditableSlide>,
    // Checking thumbnail eligibility must not load or refresh slide zero.
    dimensions: Option<(f32, f32)>,
    /// It is a copy of unsaved work, which took the place of what was opened.
    pub restored: bool,
}

impl Original {
    pub fn new(deck: Deck) -> Self {
        Self {
            deck,
            slides: vec![],
            dimensions: None,
            restored: false,
        }
    }

    pub fn restored(deck: Deck, session: &DeckSession) -> Self {
        let mut original = Self::new(deck);
        original.record_import(session);
        original.restored = true;
        original
    }

    fn record_import(&mut self, session: &DeckSession) {
        self.slides = session.slides().to_vec();
        self.dimensions = Some((session.width(), session.height()));
    }
}

/// What to draw for one slide of the window.
pub(super) enum Page {
    Original(Deck, usize),
    Edited(Box<DeckSession>),
}

impl Page {
    pub fn slide(&self) -> Result<Arc<Slide>> {
        match self {
            Page::Original(deck, index) => deck.slide(*index),
            Page::Edited(deck) => deck.to_deck()?.slide(0),
        }
        .context("preview unavailable")
    }
}

/// Where a click on a slide leads.
pub(super) enum Target {
    Slide(usize),
    Link(String),
}

/// Stops the import when the window closes.
pub(super) struct Stop(Arc<AtomicBool>);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl State {
    /// Shown as opened, without an editable session.
    pub fn reading(&self) -> bool {
        self.original.as_ref().is_some_and(|o| o.slides.is_empty())
    }

    pub fn count(&self) -> usize {
        match &self.original {
            Some(o) if o.slides.is_empty() => o.deck.len(),
            _ => self.deck.slide_count(),
        }
    }

    pub fn has_effects(&self, index: usize) -> bool {
        match &self.original {
            Some(o) if o.slides.is_empty() => o.deck.has_effects(index),
            _ => self.deck.has_effects(index),
        }
    }

    pub fn is_hidden(&self, index: usize) -> bool {
        match &self.original {
            Some(o) if o.slides.is_empty() => o.deck.is_hidden(index),
            _ => self.deck.slide(index).is_some_and(|s| s.hidden),
        }
    }

    /// The opened slide that `index` still shows unchanged.
    pub fn unchanged(&self, index: usize) -> Option<usize> {
        let original = self.original.as_ref()?;
        if original.slides.is_empty() {
            return (index < original.deck.len()).then_some(index);
        }
        if original.dimensions? != (self.deck.width(), self.deck.height()) {
            return None;
        }
        let now = self.deck.slide(index)?;
        original.slides.iter().position(|was| {
            was.id == now.id && was.background == now.background && was.elements == now.elements
        })
    }

    /// The opened slide to draw in place of `index`: while reading, for one
    /// that is saved as it was opened, and for a slide the editor holds as one
    /// picture, which is sharper from its source.
    pub fn drawn_from_original(&self, index: usize) -> Option<(Deck, usize)> {
        let at = self.unchanged(index)?;
        let original = self.original.as_ref()?;
        let whole = Box2::new(0., 0., self.deck.width(), self.deck.height());
        let picture = |s: &EditableSlide| {
            matches!(s.elements.as_slice(), [el]
                if el.bounds == whole && el.rotation_deg == 0.
                    && matches!(el.kind, ElementKind::Image { .. }))
        };
        original
            .slides
            .get(at)
            .is_none_or(|slide| slide.is_kept() || picture(slide))
            .then(|| (original.deck.clone(), at))
    }

    pub fn page(&self, index: usize) -> Result<Page> {
        Ok(match self.drawn_from_original(index) {
            Some((deck, at)) => Page::Original(deck, at),
            None => Page::Edited(Box::new(self.deck.single_slide(index)?)),
        })
    }

    /// The link under a point of the current slide, in fractions of its size.
    pub fn target(&self, x: f32, y: f32) -> Option<Target> {
        use shara2e7_core::edit::Hyperlink;
        if !self.reading() {
            let (px, py) = (x * self.deck.width(), y * self.deck.height());
            for el in self
                .current()
                .elements
                .iter()
                .rev()
                .filter(|el| !el.kind.is_hidden() && el.bounds.contains(px, py))
            {
                let mut link = el.hyperlink.as_ref();
                if let ElementKind::Shape { paragraphs, .. } = &el.kind
                    && paragraphs
                        .iter()
                        .flat_map(|p| &p.runs)
                        .any(|r| r.hyperlink.is_some())
                {
                    let mut runs = paragraphs
                        .iter()
                        .flat_map(|p| &p.runs)
                        .filter(|r| !r.text.is_empty());
                    if link.is_none()
                        && let Some(first) = runs.next().and_then(|r| r.hyperlink.as_ref())
                        && runs.all(|r| r.hyperlink.as_ref() == Some(first))
                    {
                        // A text box entirely covered by one link is a single click target.
                        link = Some(first);
                    } else {
                        let lines: Vec<_> =
                            paragraphs.iter().map(TextParagraph::plain_text).collect();
                        let slide = self
                            .deck
                            .only(self.index, el.id)
                            .ok()?
                            .to_deck()
                            .ok()?
                            .slide(0)?;
                        let written = slide.written(&lines)?;
                        let mut at = 0;
                        for p in paragraphs {
                            for run in &p.runs {
                                let end = at + run.text.len();
                                if let Some(target) = &run.hyperlink
                                    && !matches!(target, Hyperlink::Removed)
                                    && written.areas(&(at..end)).iter().any(|b| b.contains(px, py))
                                {
                                    link = Some(target);
                                }
                                at = end;
                            }
                            at += 1;
                        }
                        link?;
                    }
                }
                if let Some(target) = link {
                    return match target {
                        Hyperlink::External(url) => Some(Target::Link(url.to_string())),
                        other => other.destination(&self.deck, self.index).map(Target::Slide),
                    };
                }
            }
        }
        let original = self.original.as_ref()?;
        // Not only from the cache: drawing thumbnails pushes this slide out.
        let slide = original.deck.slide(self.unchanged(self.index)?)?;
        let (x, y) = (x * slide.page.width, y * slide.page.height);
        if let Some((_, to)) = slide.jumps.iter().rev().find(|(r, _)| r.contains(x, y)) {
            let Some(was) = original.slides.get(*to) else {
                return (original.slides.is_empty() && *to < original.deck.len())
                    .then_some(Target::Slide(*to));
            };
            let slides = self.deck.slides();
            return slides
                .iter()
                .position(|s| s.id == was.id)
                .map(Target::Slide);
        }
        slide.page.hit(x, y).map(|url| Target::Link(url.into()))
    }

    pub(super) fn sync_reading(&mut self, ui: &EditorWindow) {
        self.index = self.index.min(self.count() - 1);
        let Some(original) = &self.original else {
            return;
        };
        ui.set_count(original.deck.len() as i32);
        self.sync_sections(ui);
        ui.set_current(self.index as i32);
        ui.set_comment_count(0);
        ui.set_dirty(false);
        ui.set_can_undo(false);
        ui.set_can_redo(false);
        ui.set_slide_hidden(original.deck.is_hidden(self.index));
        ui.set_paper(Color::from_rgb_u8(255, 255, 255));
        ui.set_body(SharedString::default());
        ui.set_selection(Selection::default());
        ui.set_guides_shown(false);
        ui.set_guides(Default::default());
        // A slide that was not drawn yet brings its notes with its picture.
        let slide = original.deck.cached_slide(self.index);
        ui.set_notes(
            slide
                .as_ref()
                .map(|s| s.notes.as_str())
                .unwrap_or_default()
                .into(),
        );
        super::notes::show(ui, original.deck.note_lines(self.index));
        if let Some(slide) = slide {
            ui.set_page_width(slide.page.width);
            ui.set_page_height(slide.page.height);
        }
        self.sync_finder(ui);
    }
}

/// Build the editable session on a worker, once the first slide is drawn and
/// the returned sender says so.
pub(super) fn import(
    ui: &EditorWindow,
    state: &SharedState,
    deck: Deck,
) -> Result<mpsc::Sender<()>> {
    let (drawn, wait) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    state.borrow_mut().importing = Some(Stop(stop.clone()));
    // Err(true): part of the file could not be read.
    type Imported = std::result::Result<(DeckSession, bool), bool>;
    let slot: Arc<Mutex<Option<Imported>>> = Default::default();

    let done = slot.clone();
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_imported(move || {
        let Some(ui) = weak.upgrade() else { return };
        let Some(result) = done.lock().unwrap().take() else {
            return;
        };
        let mut s = shared.borrow_mut();
        // Unsaved work may have been restored in the meantime.
        if s.importing.take().is_none() {
            return;
        }
        match result {
            Ok((session, flattened)) => {
                if let Some(original) = &mut s.original {
                    original.record_import(&session);
                }
                ui.set_page_width(session.width());
                ui.set_page_height(session.height());
                s.baseline = session.slides().to_vec();
                s.deck = session;
                s.adopted = true;
                s.sync(&ui);
                fonts::look(&ui, &s.deck);
                s.apply_policy(&ui);
                drop(s);
                // "Still loading" is over.
                ui.set_read_only_notice(false);
                ui.set_flattened(flattened);
                if !ui.get_presenting() {
                    ui.invoke_refresh();
                }
            }
            Err(partial) => {
                ui.set_read_only_reason(if partial { 1 } else { 2 });
                ui.set_read_only_notice(true);
            }
        }
    });

    let weak = ui.as_weak();
    std::thread::Builder::new()
        .name("editor import".into())
        .spawn(move || {
            if wait.recv().is_err() {
                return;
            }
            let result = DeckSession::import(&deck, |slide| {
                ensure!(!stop.load(Ordering::Relaxed), "closed");
                Ok(shara2e7_render::render(slide, IMPORT_EDGE)?.encode_png()?)
            });
            if stop.load(Ordering::Relaxed) {
                return;
            }
            *slot.lock().unwrap() = Some(result.map_err(|error| {
                tracing::info!(%error, "presentation opened for reading only");
                deck.any_truncated()
            }));
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_imported());
        })?;
    Ok(drawn)
}

/// The address to open for a link, or `None` when only a web or mail address
/// may leave the app. Parsing also spells other scripts out in ASCII, so the
/// confirmation shows where the link really goes.
pub(super) fn address(link: &str) -> Option<String> {
    let url = url::Url::parse(link.trim()).ok()?;
    let web = matches!(url.scheme(), "http" | "https") && url.has_host();
    if url.scheme() == "mailto" {
        return Some(plain(url.as_str()));
    }
    web.then(|| url.into())
}

/// Percent-encode what the parser leaves in a mail address but an address
/// never holds as such, like quotes and spaces: the mail program could read
/// them as the end of the address and the start of another argument.
fn plain(address: &str) -> String {
    let mut out = String::with_capacity(address.len());
    for byte in address.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[test]
fn a_mail_address_is_one_plain_argument() {
    for (link, expected) in [
        (
            r#"mailto:x@y.z" /a "C:\secret.txt"#,
            "mailto:x@y.z%22%20/a%20%22C:%5Csecret.txt",
        ),
        (
            "mailto:x@y.z?subject=a\" /a \"b",
            "mailto:x@y.z?subject=a%22%20/a%20%22b",
        ),
        ("mailto:x@y.z\u{1}\u{7f}", "mailto:x@y.z%01%7F"),
        // Ordinary links stay as they are.
        ("mailto:info@example.test", "mailto:info@example.test"),
        (
            "mailto:a@example.test,b@example.test?cc=c@example.test&subject=Hello%20there",
            "mailto:a@example.test,b@example.test?cc=c@example.test&subject=Hello%20there",
        ),
        (
            "mailto:info@example.test?subject=مرحبا بكم",
            "mailto:info@example.test?subject=%D9%85%D8%B1%D8%AD%D8%A8%D8%A7%20%D8%A8%D9%83%D9%85",
        ),
    ] {
        assert_eq!(address(link).as_deref(), Some(expected), "{link}");
    }
    // Line breaks never reach the mail program.
    let broken = address("mailto:x@y.z\r\n?subject=a\tb").unwrap();
    assert!(broken.bytes().all(|b| b.is_ascii_graphic()), "{broken}");
    assert_eq!(address("file:///secret"), None);
}

pub(super) fn digits(value: &str) -> String {
    value
        .trim()
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            '٫' => '.',
            other => other,
        })
        .collect()
}

fn document_url(path: &Path) -> Option<String> {
    let path = path.canonicalize().ok()?;
    let url = url::Url::from_file_path(&path).ok()?;
    if url.has_host() || !path.is_file() {
        return None;
    }
    // Never dispatch executable files, shortcuts, scripts or shell handlers.
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "pdf" | "txt" | "png" | "jpg" | "jpeg" | "webp" | "svg" | "pptx" | "odp" | "fodp"
        | "otp" | "md" | "markdown" | "docx" | "odt" | "xlsx" | "ods" => Some(url.into()),
        _ => None,
    }
}

pub(super) fn preview_address(link: &str, source: Option<&Path>) -> Option<String> {
    if let Some(url) = address(link) {
        return Some(url);
    }
    shara2e7_core::edit::Hyperlink::external(link).ok()?;
    let path = Path::new(link);
    if path.is_absolute() {
        document_url(path)
    } else {
        document_url(&source?.parent()?.join(path))
    }
}

/// Hand a confirmed address to the default application.
pub(super) fn open_link(link: &str) {
    let Some(address) = address(link).or_else(|| {
        let file = url::Url::parse(link).ok()?;
        if file.scheme() != "file" || file.has_host() {
            return None;
        }
        document_url(&file.to_file_path().ok()?).filter(|url| url == link)
    }) else {
        return;
    };
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    if let Err(error) = std::process::Command::new(program)
        .args(args)
        .arg(&address)
        .spawn()
    {
        tracing::warn!(%error, "could not open the link");
    }
}

#[test]
fn local_links_confirm_only_documents() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("show.pptx");
    std::fs::write(dir.path().join("notes 1.pdf"), []).unwrap();
    std::fs::write(dir.path().join("start.cmd"), []).unwrap();
    let preview = preview_address("notes 1.pdf", Some(&source)).unwrap();
    assert!(preview.starts_with("file:") && preview.ends_with("notes%201.pdf"));
    for url in [
        "start.cmd",
        "javascript:alert(1)",
        "vbscript:alert(1)",
        "data:text/html,x",
        "missing.pdf",
    ] {
        assert!(preview_address(url, Some(&source)).is_none());
    }
    assert!(preview_address("notes 1.pdf", None).is_none());
}
