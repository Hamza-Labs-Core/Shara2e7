// SPDX-License-Identifier: MPL-2.0
//! Every action button is an icon whose accessible name is its tooltip: the
//! name of the action and nothing else. The tooltip shows after the
//! hover delay and hides when the pointer leaves. Pointer events go through
//! the window event API, never the system cursor.
use crate::{EditorWindow, TooltipState, editor};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, LogicalSize};
use std::time::Duration;

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}

fn editor_window() -> EditorWindow {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui
}

/// The visible elements with this accessible name.
fn shown(ui: &impl ElementRoot, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label)
        .filter(|e| e.size().width > 0.)
        .collect()
}

fn assert_named(ui: &impl ElementRoot, labels: &[&str]) {
    for label in labels {
        assert!(!shown(ui, label).is_empty(), "a button named {label:?}");
    }
}

fn tip<C: ComponentHandle>(ui: &C) -> (bool, String)
where
    for<'a> TooltipState<'a>: slint::Global<'a, C>,
{
    let state = ui.global::<TooltipState>();
    (state.get_visible(), state.get_text().to_string())
}

fn point_at(ui: &impl ComponentHandle, element: &ElementHandle) {
    let (at, size) = (element.absolute_position(), element.size());
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.),
    });
}

#[test]
fn editor_buttons_are_named_in_both_languages() {
    let ui = editor_window();
    ui.set_more_open(true);
    ui.set_ui_rtl(false);
    wait(1);
    assert_named(
        &ui,
        &[
            "Slides",
            "Sections",
            "Inspector",
            "Grid",
            "Export",
            "File",
            "Save",
            "Help",
            "Settings",
            "Slide layout",
            "More",
            "Undo",
            "Redo",
            "Smaller text",
            "Larger text",
            "Bold",
            "Italic",
            "Underline",
            "Bulleted list",
            "Turn presentation right to left (RTL)",
            "Turn presentation left to right (LTR)",
            "Text right to left",
            "Text left to right",
            "Text box",
            "Shape",
            "Table",
            "New slide",
            "Duplicate slide",
            "Move slide up",
            "Move slide down",
            "Hide slide from the show",
            "Delete slide",
            "Zoom out",
            "Zoom in",
            "Reset zoom to 100%",
            "Interface: English, left to right",
        ],
    );
    ui.set_ui_rtl(true);
    wait(1);
    assert_named(
        &ui,
        &[
            "الشرائح",
            "الأقسام",
            "خصائص",
            "شبكة",
            "تصدير",
            "ملف",
            "حفظ",
            "المساعدة",
            "الإعدادات",
            "شريحة جديدة",
            "تخطيط الشريحة",
            "المزيد",
            "تراجع",
            "إعادة",
            "غامق",
            "مائل",
            "تسطير",
            "قائمة نقطية",
            "مربع نص",
            "شكل",
            "جدول",
            "تكرار الشريحة",
            "حذف الشريحة",
            "تصغير العرض",
            "تكبير العرض",
            "تحويل العرض من اليمين إلى اليسار",
            "تحويل العرض من اليسار إلى اليمين",
            "الواجهة: العربية، من اليمين إلى اليسار",
        ],
    );
    // The error banner: a state icon and a dismiss button.
    ui.set_error("Could not save".into());
    wait(1);
    assert!(!shown(&ui, "Could not save").is_empty());
    let dismiss = shown(&ui, "إغلاق الرسالة");
    assert_eq!(dismiss.len(), 1);
    dismiss[0].invoke_accessible_default_action();
    wait(1);
    assert!(ui.get_error().is_empty(), "dismissed");
}

#[test]
fn editor_close_dialog_keep_editing_closes_it() {
    let ui = editor_window();
    ui.set_more_open(true);
    ui.set_ui_rtl(false);
    // A clean deck closes without asking.
    ui.invoke_action(crate::Command::TextBox);
    assert!(ui.get_dirty() && !ui.get_modal());
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(ui.get_confirm_close());
    assert!(ui.get_modal(), "a file dropped now is not taken");
    // Its caption has the same name and is not a button.
    let button = |label| {
        let mut found = shown(&ui, label);
        found.retain(|e| e.accessible_role() == Some(AccessibleRole::Button));
        found.pop().unwrap_or_else(|| panic!("no button {label:?}"))
    };
    // From left to right in English, and from right to left in Arabic.
    let place = |label| button(label).absolute_position().x;
    assert!(place("Save") < place("Keep editing"));
    assert!(place("Keep editing") < place("Discard changes"));
    ui.set_ui_rtl(true);
    wait(1);
    assert!(place("حفظ") > place("متابعة التحرير"));
    assert!(place("متابعة التحرير") > place("تجاهل التغييرات"));
    ui.set_ui_rtl(false);
    wait(1);
    button("Keep editing").invoke_accessible_default_action();
    wait(1);
    assert!(!ui.get_confirm_close() && !ui.get_unsaved_open());
    assert!(ui.window().is_visible() && ui.get_dirty());
}

#[test]
fn editor_tooltip_follows_the_pointer() {
    let ui = editor_window();
    ui.set_more_open(true);
    ui.set_ui_rtl(false);
    wait(1);
    let undo = shown(&ui, "Undo").remove(0);
    point_at(&ui, &undo);
    wait(100);
    assert!(!tip(&ui).0, "not before the delay");
    wait(700);
    assert_eq!(tip(&ui), (true, "Undo".into()));
    ui.window().dispatch_event(WindowEvent::PointerExited);
    wait(1);
    assert!(!tip(&ui).0, "hidden when the pointer leaves");

    // The shortcut is for screen readers.
    for label in ["Help", "Settings"] {
        point_at(&ui, &shown(&ui, label).remove(0));
        wait(700);
        assert_eq!(tip(&ui), (true, label.into()));
    }

    // In Arabic too; a click on the icon still runs the action.
    ui.set_ui_rtl(true);
    wait(1);
    let grid = shown(&ui, "شبكة").remove(0);
    point_at(&ui, &grid);
    wait(700);
    assert_eq!(tip(&ui), (true, "شبكة".into()));
    assert_eq!(grid.accessible_checked(), Some(false));
    grid.invoke_accessible_default_action();
    wait(1);
    assert_eq!(grid.accessible_checked(), Some(true), "the grid toggles");
}

#[test]
fn icon_commands_search_both_languages_and_capture_is_disabled_in_tests() {
    use slint::Model;
    let ui = editor_window();
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        for query in ["arrow", "سهم"] {
            let found = ui.invoke_filter_commands(ui.get_palette(), query.into());
            assert!(found.iter().any(|item| item.id == 900));
        }
        ui.invoke_palette_run(900);
        assert!(ui.get_selection().library_icon);
        ui.invoke_palette_run(910);
        assert!(
            ui.get_error()
                .contains(if rtl { "الشاشة" } else { "capture" })
        );
    }
}

// Original command IDs and labels, before the ribbon was split into two rows.
// Both states must expose the same ordered actions to Ctrl+K.
#[test]
fn ribbon_preserves_quick_commands() {
    use slint::Model;
    let ui = editor_window();
    ui.set_ui_rtl(false);
    ui.set_dark(false);
    let expected = [
        (102, "New presentation"),
        (930, "Templates and themes"),
        (931, "New template: Classic pitch · problem and solution"),
        (
            932,
            "New template: Executive report · results and decisions",
        ),
        (933, "New template: Project roadmap · phases and dates"),
        (934, "New template: Workshop · activity and discussion"),
        (
            935,
            "New template: Product showcase · features and benefits",
        ),
        (936, "New template: Quarterly review · revenue and expenses"),
        (937, "Apply theme: Harbour"),
        (938, "Apply theme: Slate"),
        (939, "Apply theme: Grove"),
        (940, "Apply theme: Saffron"),
        (941, "Apply theme: Iris"),
        (942, "Apply theme: Lagoon"),
        (943, "Heading Latin font"),
        (944, "Heading Arabic font"),
        (945, "Body Latin font"),
        (946, "Body Arabic font"),
        (103, "Open a presentation"),
        (891, "Reuse slides with source formatting"),
        (892, "Reuse slides with current theme"),
        (893, "Insert slides from outline"),
        (0, "Save"),
        (101, "Save as"),
        (1, "Export a .pptx copy"),
        (2, "Present from the beginning"),
        (916, "Transitions and animations"),
        (917, "Animation timing pane"),
        (918, "Slide, Section and Summary Zoom"),
        (3, "Present from the current slide"),
        (200, "Print…"),
        (201, "Save as PDF…"),
        (880, "Save slides as pictures…"),
        (881, "Copy slide as picture"),
        (882, "Record presentation with voice"),
        (883, "Record voice and audience screen"),
        (884, "Save as MP4 video…"),
        (885, "Save as animated GIF…"),
        (4, "Undo"),
        (5, "Redo"),
        (6, "New slide: Blank"),
        (7, "New slide: Title"),
        (8, "New slide: Title + content"),
        (9, "New slide: Two columns"),
        (10, "Duplicate slide"),
        (11, "Move slide up"),
        (12, "Move slide down"),
        (13, "Hide or show slide"),
        (14, "Delete slide"),
        (15, "Insert text box"),
        (16, "Insert rectangle"),
        (17, "Insert rounded rectangle"),
        (18, "Insert ellipse"),
        (19, "Insert diamond"),
        (202, "Start connector from selected shape"),
        (203, "Straight connector"),
        (204, "Elbow connector"),
        (205, "Curved connector"),
        (208, "Process diagram"),
        (209, "Cycle diagram"),
        (210, "Hierarchy diagram"),
        (211, "List diagram"),
        (20, "Insert arrow"),
        (240, "Insert Chart"),
        (241, "Edit Chart Data"),
        (21, "Insert table"),
        (22, "Bring element to front"),
        (23, "Send element to back"),
        (24, "Delete element"),
        (25, "Bold"),
        (26, "Italic"),
        (27, "Underline"),
        (28, "Smaller text"),
        (29, "Larger text"),
        (30, "Paragraph right to left"),
        (31, "Paragraph left to right"),
        (32, "Align left"),
        (33, "Align center"),
        (34, "Align right"),
        (35, "Bulleted list"),
        (36, "Show or hide the slides pane"),
        (37, "Show or hide the inspector"),
        (38, "Show or hide the grid"),
        (135, "Show or hide the guides"),
        (136, "Add a vertical guide"),
        (137, "Add a horizontal guide"),
        (138, "Show or hide the ruler"),
        (39, "Zoom in"),
        (40, "Zoom out"),
        (41, "Zoom to 100%"),
        (42, "Switch dark and light appearance"),
        (43, "التبديل إلى العربية"),
        (44, "Next slide"),
        (45, "Previous slide"),
        (47, "Font Alexandria"),
        (48, "Font Noto Naskh Arabic"),
        (146, "Distribute"),
        (75, "Justify"),
        (163, "Double strikethrough"),
        (164, "Single strikethrough"),
        (165, "Display all caps"),
        (166, "Display small caps"),
        (167, "Display original case"),
        (168, "Red underline"),
        (169, "Blue underline"),
        (170, "Underline in text colour"),
        (171, "Underline width 2 pt"),
        (172, "Automatic underline width"),
        (173, "Single underline"),
        (174, "Words only underline"),
        (175, "Double underline"),
        (176, "Heavy underline"),
        (177, "Dotted underline"),
        (178, "Heavy dotted underline"),
        (179, "Dashed underline"),
        (180, "Heavy dashed underline"),
        (181, "Long dashed underline"),
        (182, "Heavy long dashed underline"),
        (183, "Dot dash underline"),
        (184, "Heavy dot dash underline"),
        (185, "Dot dot dash underline"),
        (186, "Heavy dot dot dash underline"),
        (187, "Wavy underline"),
        (188, "Heavy wavy underline"),
        (189, "Double wavy underline"),
        (76, "Strikethrough"),
        (77, "More text colors"),
        (78, "More highlight colors"),
        (79, "More fill colors"),
        (80, "More outline colors"),
        (81, "More background colors"),
        (82, "Choose the Latin font"),
        (83, "Choose the Arabic font"),
        (84, "Choose the whole row of the table"),
        (85, "Choose the whole column of the table"),
        (86, "Choose all cells of the table"),
        (87, "Superscript"),
        (88, "Subscript"),
        (89, "Sentence case"),
        (90, "Lowercase"),
        (91, "Uppercase"),
        (92, "Capitalize each word"),
        (93, "Toggle case"),
        (120, "Numbered list"),
        (121, "Increase list level"),
        (122, "Decrease list level"),
        (123, "List styles"),
        (124, "Paragraph spacing and indents"),
        (125, "Line spacing: 1"),
        (126, "Line spacing: 1.5"),
        (127, "Line spacing: 2"),
        (150, "Text box settings"),
        (151, "Text at the top of the box"),
        (152, "Text in the middle of the box"),
        (153, "Text at the bottom of the box"),
        (154, "Let the text overflow the box"),
        (155, "Shrink the text to fit the box"),
        (156, "Resize the box to fit the text"),
        (94, "Letter spacing: very tight"),
        (95, "Letter spacing: tight"),
        (96, "Letter spacing: normal"),
        (97, "Letter spacing: loose"),
        (98, "Letter spacing: very loose"),
        (212, "Exact letter spacing"),
        (104, "Insert row above in the table"),
        (105, "Insert row below in the table"),
        (106, "Insert column left in the table"),
        (107, "Insert column right in the table"),
        (108, "Delete row in the table"),
        (109, "Delete column in the table"),
        (110, "Equal row heights in the table"),
        (111, "Equal column widths in the table"),
        (74, "White page"),
        (900, "Insert icon: Forward arrow"),
        (901, "Insert icon: Direction sign"),
        (902, "Insert icon: Check mark"),
        (903, "Insert icon: Star"),
        (904, "Insert icon: Heart"),
        (905, "Insert icon: Home"),
        (906, "Insert icon: Warning"),
        (907, "Insert icon: Speech bubble"),
        (908, "Insert icon: Bar chart"),
        (909, "Insert icon: Flag"),
        (911, "Copy formatting"),
        (912, "Paste formatting"),
        (913, "Format Painter"),
        (914, "Lock Format Painter"),
        (915, "Clear all formatting"),
        (910, "Insert screenshot"),
        (894, "Photo album: 1 per slide"),
        (895, "Photo album: 2 per slide"),
        (896, "Photo album: 4 per slide"),
        (897, "Photo album: 1 per slide with captions"),
        (898, "Photo album: 2 per slide with captions"),
        (899, "Photo album: 4 per slide with captions"),
        (242, "Insert video or sound"),
        (243, "Trim, captions and playback"),
        (244, "Play or pause media"),
        (50, "Insert picture"),
        (51, "Replace picture"),
        (52, "Crop picture"),
        (53, "Bring element forward"),
        (54, "Send element backward"),
        (55, "Paste"),
        (56, "Copy"),
        (57, "Cut"),
        (58, "Paste in this slide's design"),
        (59, "Duplicate selected objects"),
        (60, "Select all objects"),
        (61, "Group objects"),
        (62, "Ungroup objects"),
        (63, "Align objects left"),
        (64, "Align objects center"),
        (65, "Align objects right"),
        (66, "Align objects top"),
        (67, "Align objects middle"),
        (68, "Align objects bottom"),
        (69, "Equal gaps across"),
        (70, "Equal gaps down"),
        (71, "Align to the slide or to each other"),
        (213, "Turn presentation right to left (RTL)"),
        (214, "Turn presentation left to right (LTR)"),
        (215, "Turn selected slides right to left (RTL)"),
        (216, "Turn selected slides left to right (LTR)"),
        (130, "Flip horizontally"),
        (131, "Flip vertically"),
        (132, "Same width"),
        (133, "Same height"),
        (134, "Same size"),
        (160, "Change shape"),
        (161, "Go to the yellow handles of the shape"),
        (162, "Insert shape: all shapes"),
        (72, "Find"),
        (73, "Find and replace"),
        (206, "Check accessibility"),
        (207, "Reading order"),
        (140, "Check spelling"),
        (141, "Turn the lines under misspelled words on or off"),
        (142, "Text language: English (US)"),
        (143, "Text language: English (UK)"),
        (144, "Text language: Arabic"),
        (145, "Check or skip the spelling of the selected text"),
        (950, "Protect presentation"),
        (951, "Compare presentations"),
        (970, "Save embedded file…"),
        (971, "Insert symbol…"),
        (972, "Insert or edit equation…"),
        (973, "Pen"),
        (974, "Highlighter"),
        (975, "Stroke eraser"),
        (976, "Point eraser"),
        (977, "Ink to shape"),
        (49, "About Shara2e7"),
        (921, "Normal"),
        (922, "Slide Sorter"),
        (923, "Outline"),
        (924, "Notes Page"),
        (925, "Greyscale"),
        (926, "Black and White"),
        (927, "Slide Master"),
        (46, "Check for updates"),
    ];
    for expanded in [false, true] {
        ui.set_more_open(expanded);
        let model = ui.get_palette();
        for (id, label) in [(240, "إدراج مخطط بياني"), (241, "تعديل بيانات المخطط")]
        {
            assert!(model.iter().any(|item| item.id == id && item.ar == label));
        }
        let after: Vec<_> = model
            .iter()
            .map(|item| (item.id, item.en.to_string()))
            .collect();
        assert_eq!(after.len(), 261);
        let actual: Vec<_> = after
            .iter()
            .map(|(id, label)| (*id, label.as_str()))
            .collect();
        assert_eq!(actual.as_slice(), expected.as_slice());
        // Each command has an id of its own, below those of the recent files.
        let recent = ui.global::<crate::RecentFiles>().get_first_command();
        let ids: std::collections::BTreeSet<_> = after.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), after.len(), "an id is used twice");
        assert!(ids.iter().all(|id| (0..recent).contains(id)));
    }
}
