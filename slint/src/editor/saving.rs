// SPDX-License-Identifier: MPL-2.0
//! Saving over the open file, and the offer after an interrupted save.
use super::*;
use crate::store::{Stop, replace};
use shara2e7_core::edit::{EditableSlide, PictureEffects};
use shara2e7_core::loss::{Loss, LossKind};
use shara2e7_core::write::{
    OdpFormat, PowerPointFormat, odp_design_losses, odp_rewrites, patch_powerpoint,
    write_bytes_atomic, write_markdown_deck, write_odp_format_bytes, write_powerpoint_bytes,
};
use std::collections::HashMap;

pub(super) fn odf_format(path: &Path) -> Option<OdpFormat> {
    let ext = path.extension()?;
    [
        ("odp", OdpFormat::Presentation),
        ("otp", OdpFormat::Template),
        ("fodp", OdpFormat::FlatXml),
    ]
    .into_iter()
    .find_map(|(suffix, format)| ext.eq_ignore_ascii_case(suffix).then_some(format))
}

pub(super) fn odp(path: &Path) -> bool {
    odf_format(path).is_some()
}

pub(super) fn markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

pub(super) fn svg(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

pub(super) fn pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

pub(super) fn render_export_only(path: &Path) -> bool {
    svg(path) || pdf(path)
}

pub(super) fn powerpoint(path: &Path) -> Option<PowerPointFormat> {
    let ext = path.extension()?;
    [
        ("pptx", PowerPointFormat::Presentation),
        ("ppsx", PowerPointFormat::Show),
        ("potx", PowerPointFormat::Template),
        ("pptm", PowerPointFormat::MacroEnabled),
    ]
    .into_iter()
    .find_map(|(suffix, format)| ext.eq_ignore_ascii_case(suffix).then_some(format))
}

impl State {
    pub fn replaceable(&self) -> bool {
        self.document.imported()
            && self
                .source
                .as_deref()
                .is_some_and(|path| odp(path) || markdown(path) || powerpoint(path).is_some())
    }

    /// The opened file with only the edited places changed.
    fn kept(&self, format: PowerPointFormat) -> Option<Vec<u8>> {
        let input = self.document.input()?;
        patch_powerpoint(input, &self.baseline, &self.deck, format)
    }

    /// The file to write, and whether it is the opened one with only the
    /// edited places changed.
    pub fn packed(&self, path: &Path, rtl: bool) -> Result<(Vec<u8>, bool)> {
        if let Some(odf) = odf_format(path) {
            ensure!(
                !self.policy.protected() && !self.policy.marked && !self.policy.requires_verifier(),
                "protection requires PowerPoint"
            );
            let original = self
                .document
                .input()
                .filter(|_| self.source.as_deref().is_some_and(odp))
                .map(|bytes| (bytes, self.baseline.as_slice()));
            tracing::debug!(
                format = ?odf,
                slides = self.deck.slide_count(),
                preserving = original.is_some(),
                "writing OpenDocument presentation"
            );
            return Ok((write_odp_format_bytes(&self.deck, odf, original)?, true));
        }
        if markdown(path) {
            ensure!(
                !self.policy.protected() && !self.policy.marked && !self.policy.requires_verifier(),
                "protection requires PowerPoint"
            );
            tracing::debug!(
                slides = self.deck.slide_count(),
                "writing Markdown slide deck"
            );
            return Ok((write_markdown_deck(&self.deck)?, false));
        }
        if svg(path) {
            ensure!(
                !self.policy.protected() && !self.policy.requires_verifier(),
                "cannot export encrypted presentation"
            );
            let slide = self.page(self.index)?.slide()?;
            return Ok((
                super::slide_pictures::export_slide_svg_bytes(&slide)?,
                false,
            ));
        }
        if pdf(path) {
            ensure!(
                !self.policy.protected() && !self.policy.requires_verifier(),
                "cannot export encrypted presentation"
            );
            let title = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    if rtl {
                        "عرض تقديمي".into()
                    } else {
                        "Presentation".into()
                    }
                });
            return Ok((
                super::print::export_state_pdf_bytes(self, &title, rtl)?,
                false,
            ));
        }
        let format = powerpoint(path).context("unknown PowerPoint format")?;
        let _span =
            tracing::info_span!("save_powerpoint", ?format, slides = self.deck.slide_count())
                .entered();
        let (bytes, kept) = match self.kept(format) {
            Some(bytes) => (bytes, true),
            None => (write_powerpoint_bytes(&self.deck, format)?, false),
        };
        Ok((self.policy.wrap(bytes)?, kept))
    }

    pub fn reads_back_for(&self, path: &Path, bytes: &[u8]) -> bool {
        if svg(path) {
            return bytes.starts_with(b"<svg");
        }
        if pdf(path) {
            return bytes.starts_with(b"%PDF-");
        }
        if markdown(path) {
            return !self.policy.protected()
                && shara2e7_core::open_markdown_deck(bytes)
                    .is_ok_and(|deck| deck.len() == self.deck.slide_count());
        }
        self.policy.read_back(bytes, self.deck.slide_count())
    }

    /// The opened file stays the base of the next save.
    pub fn update_source(&mut self) {
        self.document.keep_source();
        self.baseline = self.deck.slides().to_vec();
    }

    pub fn recovery_offer(&self, rtl: bool) -> Option<String> {
        self.recovered.as_ref().map(|found| found.message(rtl))
    }

    fn odp_losses(&self, format: OdpFormat, rtl: bool) -> String {
        let slides = self.deck.slides();
        let animated = slides
            .iter()
            .filter(|s| s.motion.effects.iter().any(|e| e.on_slide(s)))
            .count();
        let original = self
            .document
            .input()
            .filter(|_| self.source.as_deref().is_some_and(odp));
        // What goes back into the file as it was is no loss.
        let rewritten = original.and_then(|bytes| {
            odp_rewrites(&self.deck, format, (bytes, self.baseline.as_slice())).ok()
        });
        let baseline_by_id: HashMap<_, _> = self.baseline.iter().map(|s| (s.id, s)).collect();
        let original = original.is_some();
        let designs = match &rewritten {
            Some(found) => found.designs,
            None => odp_design_losses(&self.deck),
        };
        let clips = format == OdpFormat::FlatXml
            && (rewritten.as_ref().is_some_and(|found| found.media)
                || slides
                    .iter()
                    .flat_map(|s| &s.elements)
                    .any(|el| el.clip().is_some()));
        if animated == 0
            && !clips
            && designs == 0
            && let Some(rewritten) = &rewritten
            && rewritten.elements.is_empty()
            && !rewritten.embedded
            && !rewritten.rasterized
            && slides.iter().all(|slide| {
                baseline_by_id.get(&slide.id).is_some_and(|before| {
                    before.fade == slide.fade
                        && before.motion == slide.motion
                        && before.advance_ms == slide.advance_ms
                        && before.recording == slide.recording
                })
            })
        {
            return String::new();
        }
        let mut warnings = Vec::new();
        let mut add = |en, ar| warnings.push(if rtl { ar } else { en });
        if animated > 0 {
            shara2e7_core::diagnostics::Event::AnimationWarning {
                odp: true,
                kept: original,
                slides: animated,
            }
            .record();
            add("• Object animations", "• حركات الكائنات");
        }
        if self
            .deck
            .losses()
            .iter()
            .any(|loss| loss.kind == LossKind::Macros)
        {
            add("• Macros", "• وحدات الماكرو");
        }
        let elements: Vec<_> = match &rewritten {
            Some(rewritten) => rewritten.elements.clone(),
            None => slides.iter().flat_map(|s| &s.elements).collect(),
        };
        let elements = || elements.iter();
        // An OpenDocument file can have the designs of this app. Its own slides lose nothing.
        if slides
            .iter()
            .any(|s| s.is_kept() && !(original && baseline_by_id.contains_key(&s.id)))
            || self.source.as_deref().is_some_and(|p| !odp(p))
        {
            add(
                "• PowerPoint design, master slides, animations, links and comments",
                "• التصميم وشرائح القالب والحركات والروابط والتعليقات في PowerPoint",
            );
        }
        if slides.iter().any(|s| s.recording.is_some()) {
            add(
                "• Recorded voice and audience screen",
                "• الصوت المسجّل وشاشة الجمهور",
            );
        }
        // Morph, vortex and prism have no name in this format.
        let unnamed = |s: &EditableSlide| matches!(s.motion.transition.kind, 6..=8);
        if slides
            .iter()
            .any(|s| s.fade || s.advance_ms.is_some() || unnamed(s))
            || self.deck.show_settings() != &Default::default()
        {
            add(
                "• Transitions, timings and slide show settings",
                "• الانتقالات والتوقيتات وإعدادات عرض الشرائح",
            );
        }
        if elements().any(|e| matches!(e.kind, ElementKind::Kept { .. })) {
            add(
                "• Embedded objects, charts, connectors and media kept only in PowerPoint",
                "• الكائنات المضمّنة والمخططات والموصلات والوسائط المحفوظة في PowerPoint فقط",
            );
        }
        if elements().any(|e| matches!(e.kind, ElementKind::SmartArt(_))) {
            add(
                "• SmartArt editing (diagrams become ordinary shapes)",
                "• تعديل رسومات SmartArt (تصبح أشكالًا عادية)",
            );
        }
        if rewritten.as_ref().is_some_and(|found| found.embedded) {
            add(
                "• Embedded or 3D objects you changed or deleted",
                "• الكائنات المضمّنة أو ثلاثية الأبعاد التي عدّلتها أو حذفتها",
            );
        }
        if rewritten.as_ref().is_some_and(|found| found.rasterized) {
            add(
                "• Drawings you changed or deleted that the editor shows only as pictures",
                "• الرسوم التي عدّلتها أو حذفتها ولا يعرضها المحرّر إلا كصور",
            );
        }
        if designs > 0 {
            add(
                "• Groups, charts, lines or other master slide objects that this format can't keep whole",
                "• مجموعات أو مخططات أو خطوط أو كائنات أخرى في شرائح القالب لا تحفظها هذه الصيغة كاملة",
            );
        }
        if clips {
            add(
                "• Embedded audio and video clips (Flat ODF does not store package media)",
                "• مقاطع الصوت والفيديو المضمّنة (لا تحفظ صيغة Flat ODF وسائط الحزمة)",
            );
        }
        if elements().any(|e|!e.groups.is_empty() || !e.flip.is_none() || matches!(&e.kind, ElementKind::Image{crop,effects,..} if *crop!=Default::default() || PictureEffects{mask:Default::default(),..*effects}!=Default::default())){
            add("• Grouping, flips, picture cropping and effects","• التجميع والانعكاس واقتصاص الصور وتأثيراتها");
        }
        if elements().any(|e| {
            matches!(
                &e.kind,
                ElementKind::Table { .. } | ElementKind::Shape { .. }
            )
        }) {
            add(
                "• Advanced text, shape and table formatting",
                "• التنسيق المتقدم للنصوص والأشكال والجداول",
            );
        }
        if self.deck.import_flattened()
            && slides.iter().any(|s| {
                baseline_by_id
                    .get(&s.id)
                    .is_some_and(|b| !s.elements.starts_with(&b.elements))
            })
        {
            add(
                "• Edited slide backgrounds may become pictures",
                "• قد تتحول خلفيات الشرائح المعدّلة إلى صور",
            );
        }
        warnings.join("\n")
    }

    /// What the file loses when it is written again from the slides, one kind
    /// a line.
    fn losses(&self, rtl: bool, pptm: bool, kept: impl FnOnce() -> bool) -> String {
        let mut losses = self.deck.losses();
        if pptm {
            losses.retain(|loss| loss.kind != LossKind::Macros);
        }
        for &kind in self.missing() {
            if losses.iter().all(|loss| loss.kind != kind) {
                let slides = vec![];
                losses.push(Loss { kind, slides });
            }
        }
        let total = self.deck.slide_count();
        let mut deleted = self.deck.deleted_objects();
        if !deleted.is_empty() {
            let kinds = deleted.len();
            shara2e7_core::diagnostics::Event::ObjectsDeleted { kinds }.record();
        }
        let mut lines = vec![];
        if !losses.is_empty() {
            let kept = kept();
            if !kept {
                deleted.retain(|gone| losses.iter().all(|loss| loss.kind != gone.kind));
            }
            lines.push(powerpoint_warning(losses, total, rtl, kept));
        }
        // These are gone also from a file that keeps all the rest.
        lines.extend(
            deleted
                .iter()
                .map(|gone| shara2e7_core::loss::message(std::slice::from_ref(gone), total, rtl)),
        );
        lines.retain(|line| !line.is_empty());
        lines.join("\n")
    }
}

fn powerpoint_warning(mut losses: Vec<Loss>, total: usize, rtl: bool, kept: bool) -> String {
    let timing = |loss: &Loss| matches!(loss.kind, LossKind::Animations | LossKind::TextAnimations);
    if kept {
        // Retaining the package does not cancel a reported timing loss.
        losses.retain(timing);
    }
    if losses.iter().any(timing) {
        shara2e7_core::diagnostics::Event::AnimationWarning {
            odp: false,
            kept,
            slides: total,
        }
        .record();
    }
    losses
        .iter()
        .map(|loss| {
            let mut line = shara2e7_core::loss::message(std::slice::from_ref(loss), total, rtl);
            if loss.kind == LossKind::Animations {
                line.push_str(if rtl {
                    " (بما فيها التوقيتات والمشغّلات المستوردة)"
                } else {
                    " (including imported timing and triggers)"
                });
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState, install_dir: Option<PathBuf>) {
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_save_current(move |confirmed| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_update_installing() || ui.get_read_only() || !ui.invoke_flush() {
            return;
        }
        let mut s = shared.borrow_mut();
        let Some(path) = s.source.clone() else { return };
        let rtl = ui.get_ui_rtl();
        if install_dir
            .as_deref()
            .is_some_and(|dir| crate::update::is_inside_install_dir(&path, dir))
        {
            ui.set_error(inside_install_dir(rtl).into());
            return;
        }
        let format = powerpoint(&path);
        let is_odf = odp(&path);
        let is_md = markdown(&path);
        if format.is_none() && !is_odf && !is_md {
            return;
        }
        let pptm = format == Some(PowerPointFormat::MacroEnabled);
        ui.set_macro_source(pptm);
        if !is_odf && !is_md && !s.deck.can_rewrite_original() && format.and_then(|kind| s.kept(kind)).is_none() {
            tracing::info!(pptm, "offering a copy to protect original slide XML");
            ui.set_copy_only(true);
            ui.set_save_warning(if rtl {
                "سيؤدي استبدال الملف إلى تحويل شرائح إلى صور وفقدان النصوص والعناصر القابلة للتحرير. احفظ نسخة للاحتفاظ بالأصل."
            } else {
                "Replacing this file would turn slides into pictures and lose editable text and objects. Save a copy to keep the original."
            }.into());
            return;
        }
        let Ok((bytes, kept)) = s.packed(&path, rtl) else {
            ui.set_error(crate::store::failure(rtl).into());
            return;
        };
        let mut loss = if let Some(format) = odf_format(&path) {
            s.odp_losses(format, rtl)
        } else if is_md {
            String::new()
        } else {
            s.losses(rtl, pptm, || kept)
        };
        if !loss.is_empty() {
            loss.insert_str(
                0,
                if rtl {
                    "سيؤدي استبدال الملف إلى فقدان ما يلي منه:\n"
                } else {
                    "Replacing the file will remove this from it:\n"
                },
            );
        }
        let count = s.deck.slide_count();
        let stamp = maktab_kit::recovery::stamp(&bytes);
        let restored = s.restored_bytes(&bytes);
        let State { document, policy, .. } = &mut *s;
        let result = document.save(&path, bytes, &loss, rtl, confirmed, |data| {
            if is_md {
                !policy.protected()
                    && shara2e7_core::open_markdown_deck(data).is_ok_and(|d| d.len() == count)
            } else {
                policy.read_back(data, count)
            }
        });
        s.give_mark(&path, restored);
        match result {
            Ok(()) => {
                if kept {
                    s.update_source();
                } else {
                    if pptm {
                        s.deck.accept_pptm_losses();
                    } else {
                        s.deck.accept_losses();
                    }
                    ui.set_flattened(false);
                }
                s.deck.mark_clean();
                s.private_source = s.policy.protected();
                s.apply_policy(&ui);
                s.is_in_file(stamp);
                ui.set_dirty(false);
            }
            Err(Stop::Copy(message)) => {
                ui.set_copy_only(true);
                ui.set_save_warning(message.into());
            }
            Err(Stop::Ask(message)) => ui.set_save_warning(message.into()),
            Err(Stop::Failed) => {
                ui.set_error(crate::store::failure(rtl).into());
                return;
            }
        }
        ui.set_error(Default::default());
    });
    let shared = state.clone();
    ui.on_odp_losses(move |path, rtl| {
        odf_format(Path::new(path.as_str())).map_or_else(Default::default, |format| {
            shared.borrow().odp_losses(format, rtl).into()
        })
    });
    ui.on_is_odf(|path| odp(Path::new(path.as_str())));
    let shared = state.clone();
    ui.on_save_losses(move |rtl| {
        let s = shared.borrow();
        s.losses(rtl, false, || {
            s.kept(PowerPointFormat::Presentation).is_some()
        })
        .into()
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_answer_recovered(move |open| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(found) = shared.borrow_mut().recovered.take() else {
            return;
        };
        let done = if open {
            ui.invoke_open_file(found.path().to_string_lossy().as_ref().into())
        } else {
            found.discard()
        };
        if !done {
            ui.set_error(recovered_failed(open, ui.get_ui_rtl()).into());
        }
    });
}

pub(super) fn offer(ui: &EditorWindow, message: Option<String>) {
    if let Some(message) = message {
        ui.invoke_offer_recovered(message.into());
    }
}

pub(super) fn inside_install_dir(rtl: bool) -> &'static str {
    if rtl {
        "لا يمكن الحفظ داخل مجلد تثبيت التطبيق لأنه يُستبدل عند التحديث. اختر مجلدًا آخر مثل المستندات."
    } else {
        "Cannot save inside the application installation folder because updates replace it. Choose another folder such as Documents."
    }
}

/// Why a new file was not written. `replace`: the place came from the
/// system's window, where the name of an existing file is fine.
pub(crate) fn not_saved(replace: bool, rtl: bool) -> &'static str {
    match (replace, rtl) {
        (true, false) => {
            "Could not save there. If the file is open in another program, close it first, or choose another name or folder."
        }
        (true, true) => {
            "تعذّر الحفظ في هذا المكان. إذا كان الملف مفتوحًا في برنامج آخر فأغلقه أولًا، أو اختر اسمًا أو مجلدًا آخر."
        }
        (false, false) => {
            "Save failed. Choose an unused .pptx, .ppsx, .potx, .odp, .fodp, .otp, .md, .svg or .pdf path and check write access."
        }
        (false, true) => {
            "تعذّر الحفظ. اختر مسارًا جديدًا بامتداد .pptx أو .ppsx أو .potx أو .odp أو .fodp أو .otp أو .md أو .svg أو .pdf وتحقّق من الأذونات."
        }
    }
}

impl SaveFailure {
    pub(super) fn from_io(error: &std::io::Error) -> Self {
        use std::io::ErrorKind;
        shara2e7_core::diagnostics::Event::SaveError(error.kind()).record();
        tracing::warn!(kind = ?error.kind(), "presentation destination unavailable");
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::Full,
            ErrorKind::ReadOnlyFilesystem => Self::ReadOnly,
            ErrorKind::NotFound | ErrorKind::NotADirectory => Self::Missing,
            // Windows can report a removed device as not ready or disconnected.
            #[cfg(windows)]
            _ if matches!(error.raw_os_error(), Some(15 | 21 | 53 | 67 | 1167)) => Self::Missing,
            #[cfg(windows)]
            _ if error.raw_os_error() == Some(19) => Self::ReadOnly,
            _ => Self::Other,
        }
    }

    fn from_write(error: &anyhow::Error, appeared: bool) -> Self {
        if appeared {
            return Self::Refused(Refused::Changed);
        }
        error
            .downcast_ref::<std::io::Error>()
            .map_or(Self::Other, Self::from_io)
    }

    pub(super) fn message(&self, replace: bool, rtl: bool) -> String {
        match (self, rtl) {
            (Self::Full, false) => "The drive is full. Free some space or save to another drive.",
            (Self::Full, true) => "القرص ممتلئ. وفّر بعض المساحة أو احفظ على قرص آخر.",
            (Self::ReadOnly, false) => "The drive or folder is read-only. Choose a folder you can write to.",
            (Self::ReadOnly, true) => "القرص أو المجلد للقراءة فقط. اختر مجلدًا يمكنك الحفظ فيه.",
            (Self::Missing, false) => "The drive or folder is no longer available. Reconnect the drive or choose another folder.",
            (Self::Missing, true) => "القرص أو المجلد لم يعد متاحًا. أعد توصيل القرص أو اختر مجلدًا آخر.",
            (Self::InsideInstallDir, _) => inside_install_dir(rtl),
            (Self::Refused(why), _) => return refused(why, rtl),
            (Self::Other, _) => not_saved(replace, rtl),
        }.into()
    }
}

/// Write a file at `path`, where none was. One that another program put there
/// meanwhile stays. It gets the download `mark` of the presentation.
pub(super) fn first(
    path: &Path,
    bytes: &[u8],
    source: Option<&Path>,
    mark: &Mark,
    replace: bool,
) -> std::result::Result<(), SaveFailure> {
    write_bytes_atomic(bytes, path, source, false).map_err(|error| {
        // Only the system picker can authorize replacing an existing file.
        SaveFailure::from_write(&error, replace && path.exists())
    })?;
    mark.settle(path, bytes);
    Ok(())
}

/// Put `bytes` in the place of the file at `path` that held `seen`. What
/// another program saved there meanwhile stays, until the last moment. The file
/// gets the download `mark` of the presentation.
pub(super) fn over(
    path: &Path,
    bytes: &[u8],
    seen: &[u8],
    mark: &Mark,
    rtl: bool,
) -> std::result::Result<(), Refused> {
    // The writer itself compares what it reads back with `bytes`.
    let done = replace(path, bytes, |now| now == seen, |_| true, rtl);
    mark.settle_replaced(path, bytes, &done);
    done
}

/// Why the file in the place that was chosen was not replaced.
pub(super) fn refused(why: &Refused, rtl: bool) -> String {
    match (why, rtl) {
        // There is no question here: the system's window asks the next time.
        (Refused::Changed | Refused::Busy, false) => {
            "Another program changed that file while you were saving, so it was not replaced. Save again to replace it, or choose another name.".into()
        }
        (Refused::Changed | Refused::Busy, true) => {
            "غيّر برنامج آخر هذا الملف أثناء الحفظ، فلم يُستبدل. احفظ مرة أخرى لاستبداله، أو اختر اسمًا آخر.".into()
        }
        _ => why.message(rtl),
    }
}

fn recovered_failed(opening: bool, rtl: bool) -> &'static str {
    match (opening, rtl) {
        (true, false) => "Could not open the other version. It is still beside the file.",
        (true, true) => "تعذّر فتح النسخة الأخرى. ما زالت بجوار الملف.",
        (false, false) => "Could not delete the other version. It is still beside the file.",
        (false, true) => "تعذّر حذف النسخة الأخرى. ما زالت بجوار الملف.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn keeping_the_package_never_hides_a_timing_loss() {
        for (rtl, label) in [(false, "Animations"), (true, "الحركات")] {
            let losses = [LossKind::Design, LossKind::Animations].map(|kind| Loss {
                kind,
                slides: vec![1],
            });
            let warning = powerpoint_warning(losses.to_vec(), 1, rtl, true);
            assert!(warning.contains(label));
            assert_eq!(warning.lines().count(), 1);
        }
    }

    #[test]
    fn save_as_explains_system_errors_in_both_languages() {
        use std::io::ErrorKind;
        for (kind, en, ar) in [
            (ErrorKind::StorageFull, "full", "ممتلئ"),
            (ErrorKind::ReadOnlyFilesystem, "read-only", "للقراءة فقط"),
            (ErrorKind::NotFound, "no longer available", "لم يعد متاحًا"),
        ] {
            let error =
                anyhow::Error::new(std::io::Error::from(kind)).context("create temporary file");
            let failure = SaveFailure::from_write(&error, false);
            for replace in [false, true] {
                assert!(failure.message(replace, false).contains(en));
                assert!(failure.message(replace, true).contains(ar));
            }
        }
        let error = anyhow::Error::new(std::io::Error::from(ErrorKind::Other));
        assert!(matches!(
            SaveFailure::from_write(&error, false),
            SaveFailure::Other
        ));
    }

    #[test]
    fn only_the_file_that_was_seen_is_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deck.pptx");
        fs::write(&path, "theirs").unwrap();
        let refusal = over(&path, b"ours", b"before", &Mark::default(), false).unwrap_err();
        assert!(matches!(refusal, Refused::Changed));
        assert!(refused(&refusal, false).contains("not replaced"));
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        over(&path, b"ours", b"theirs", &Mark::default(), false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"ours");
    }

    /// The name was free when Save As looked.
    #[test]
    fn a_file_that_came_meanwhile_is_not_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deck.pptx");
        first(&path, b"theirs", None, &Mark::default(), true)
            .ok()
            .unwrap();
        let refusal = first(&path, b"ours", None, &Mark::default(), true);
        assert!(matches!(
            refusal,
            Err(SaveFailure::Refused(Refused::Changed))
        ));
        let typed = first(&path, b"ours", None, &Mark::default(), false);
        assert!(matches!(typed, Err(SaveFailure::Other)));
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    /// Another program holds the file when Save As starts, and finishes its own
    /// save while Save As waits for it.
    #[cfg(windows)]
    #[test]
    fn what_another_program_saves_meanwhile_stays() {
        use std::{io::Write, os::windows::fs::OpenOptionsExt, time::Duration};
        const FILE_SHARE_READ: u32 = 1;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deck.pptx");
        fs::write(&path, "before").unwrap();
        let mut options = fs::File::options();
        options.write(true).share_mode(FILE_SHARE_READ);
        let mut theirs = options.open(&path).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                // Written before it lets go, so that nothing comes between.
                theirs.write_all(b"theirs").unwrap();
                drop(theirs);
            });
            assert!(over(&path, b"ours", b"before", &Mark::default(), false).is_err());
        });
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
    }

    /// PowerPoint opens a downloaded file in Protected View, and a copy too. A
    /// presentation of one's own does not get the mark of the file it replaces.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn only_a_copy_of_a_downloaded_presentation_is_marked() {
        use crate::download_mark::tests::{marked, put};
        i_slint_backend_testing::init_no_event_loop();
        for downloaded in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let [source, fresh, old, last] =
                ["source", "fresh", "old", "last"].map(|n| folder.path().join(format!("{n}.pptx")));
            for file in [&source, &old, &last] {
                fs::write(file, "before").unwrap();
            }
            if downloaded {
                put(&source);
            } else {
                put(&old);
                put(&last);
            }
            let deck = DeckSession::new_blank(shara2e7_core::edit::SlideAspect::Widescreen16x9);
            let ui = editor(deck.unwrap(), Some(source.clone())).unwrap();
            let name = |path: &Path| SharedString::from(path.to_str().unwrap());
            // Two exports, to a new name and over a file, and Save as.
            assert!(ui.invoke_save_to(name(&fresh), true), "{}", ui.get_error());
            // The opened file may be gone by the time of the save.
            fs::remove_file(&source).unwrap();
            assert!(ui.invoke_save_over(name(&old), true), "{}", ui.get_error());
            assert!(
                ui.invoke_save_over(name(&last), false),
                "{}",
                ui.get_error()
            );
            for file in [&fresh, &old, &last] {
                assert_eq!(marked(file), downloaded, "{file:?}");
            }
            // The open file is the one that it was saved to.
            let again = folder.path().join("again.pptx");
            assert!(ui.invoke_save_to(name(&again), false), "{}", ui.get_error());
            assert_eq!(marked(&again), downloaded);
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_other_version_of_a_downloaded_presentation_is_marked() {
        use crate::download_mark::tests::{marked, put};
        i_slint_backend_testing::init_no_event_loop();
        let deck = DeckSession::new_blank(shara2e7_core::edit::SlideAspect::Widescreen16x9);
        let bytes = shara2e7_core::write::write_pptx_bytes(&deck.unwrap()).unwrap();
        for downloaded in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("deck.pptx");
            crate::store::simulate_interrupted(&path, &bytes, b"other").unwrap();
            if downloaded {
                put(&path);
            }
            let _ui = open_editor(path, bytes.clone()).unwrap();
            // The open file, and the other version under its new name.
            let files = fs::read_dir(folder.path()).unwrap();
            let marks: Vec<_> = files
                .map(|file| file.unwrap().path())
                .filter(|file| file.extension().is_some_and(|e| e == "pptx"))
                .map(|file| marked(&file))
                .collect();
            assert_eq!(marks, [downloaded; 2]);
        }
    }

    #[test]
    fn save_as_replaces_a_file_that_is_there() {
        i_slint_backend_testing::init_no_event_loop();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deck.pptx");
        fs::write(&path, "before").unwrap();
        let deck = DeckSession::new_blank(shara2e7_core::edit::SlideAspect::Widescreen16x9);
        let ui = editor(deck.unwrap(), None).unwrap();
        let name = SharedString::from(path.to_str().unwrap());
        // A path that was typed never replaces one.
        assert!(!ui.invoke_save_to(name.clone(), false));
        assert_eq!(fs::read(&path).unwrap(), b"before");
        assert!(ui.invoke_save_over(name.clone(), false));
        assert_eq!((ui.get_error(), ui.get_document_path()), ("".into(), name));
        assert!(shara2e7_core::open(&fs::read(&path).unwrap()).is_ok());
    }
}
