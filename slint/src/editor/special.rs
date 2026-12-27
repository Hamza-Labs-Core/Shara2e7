// SPDX-License-Identifier: MPL-2.0
//! Selection-aware insertions. A dialog never opens a file or writes one
//! until the user confirms the destination and the warning.
use super::*;
use shara2e7_core::edit::{InkStroke, SlideAspect, Typed, type_text};
use slint::{ModelRc, VecModel};
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;

const COMMON: &str = "±×÷−≠≤≥≈∞∑∏∫√∂πθβαΩ∈∉⊂∩∪∅∀∃→←↔°²³٪؉،؛؟٫٬﷽ﷲ﷼۞۝✓★©®™€£¥";
fn arabic(c: char) -> &'static str {
    match c {
        '±' => "زائد أو ناقص",
        '×' => "ضرب",
        '÷' => "قسمة",
        '−' => "ناقص",
        '+' => "زائد",
        '=' => "يساوي",
        '≠' => "لا يساوي",
        '≤' => "أصغر من أو يساوي",
        '≥' => "أكبر من أو يساوي",
        '≈' => "تقريبا",
        '∞' => "لانهاية ما لا نهاية",
        '∑' => "مجموع جمع",
        '∏' => "حاصل ضرب",
        '∫' => "تكامل",
        '√' => "جذر تربيعي",
        '∂' => "مشتقة جزئية",
        'π' => "باي ط",
        'θ' => "ثيتا",
        'α' => "ألفا",
        'β' => "بيتا",
        'Ω' => "أوميغا",
        '∈' => "ينتمي",
        '∅' => "مجموعة خالية",
        '→' => "سهم يمين",
        '←' => "سهم يسار",
        '↔' => "سهم الاتجاهين",
        '°' => "درجة",
        '²' => "تربيع",
        '³' => "تكعيب",
        '٪' => "نسبة مئوية",
        '؉' => "في الألف",
        '،' => "فاصلة عربية",
        '؛' => "فاصلة منقوطة",
        '؟' => "علامة استفهام",
        '٫' => "فاصل عشري",
        '٬' => "فاصل الآلاف",
        '﷽' => "بسملة",
        'ﷲ' => "الله",
        '﷼' => "ريال",
        '۞' => "ربع الحزب",
        '۝' => "نهاية آية",
        '✓' => "علامة صح",
        '★' => "نجمة",
        '©' => "حقوق النشر",
        '€' => "يورو",
        '\u{1ee00}'..='\u{1eeff}' => "رياضيات عربية",
        '\u{0600}'..='\u{06ff}' => "عربي",
        '\u{2200}'..='\u{22ff}' => "رياضيات",
        '\u{2190}'..='\u{21ff}' => "سهم",
        _ => "",
    }
}

fn symbols(query: &str, category: i32, recent: &[char]) -> Vec<char> {
    let q = query.trim().to_lowercase();
    let code = q
        .strip_prefix("u+")
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .and_then(char::from_u32);
    let direct = code.or_else(|| query.parse::<char>().ok());
    let ranges: &[(u32, u32)] = match category {
        1 => &[
            (0x600, 0x6ff),
            (0x750, 0x77f),
            (0x8a0, 0x8ff),
            (0xfdf0, 0xfdfd),
        ],
        2 => &[(0x1ee00, 0x1eeff)],
        3 => &[(0x2200, 0x22ff), (0x2a00, 0x2aff), (0x1d400, 0x1d7ff)],
        4 => &[(0x370, 0x3ff)],
        5 => &[(0x2190, 0x21ff), (0x27f0, 0x27ff)],
        6 => &[(0x2000, 0x206f), (0x20a0, 0x20cf)],
        7 => &[],
        _ => &[
            (0x20, 0x2ff),
            (0x370, 0x3ff),
            (0x600, 0x6ff),
            (0x2000, 0x2bff),
            (0x1ee00, 0x1eeff),
            (0x1f300, 0x1faff),
        ],
    };
    let mut seen = std::collections::HashSet::new();
    let defaults = match category {
        0 => COMMON,
        1 => "،؛؟٪؉٫٬۞۝﷽ﷲ﷼",
        3 => "±×÷−≠≤≥≈∞∑∏∫√∂",
        _ => "",
    };
    let mut results = Vec::new();
    if let Some(c) = direct.filter(|c| !c.is_control() && !matches!(*c, '\u{fffe}' | '\u{ffff}')) {
        results.push(c);
        seen.insert(c);
    }
    let previous = if matches!(category, 0 | 7) {
        recent
    } else {
        &[]
    };
    for c in previous.iter().copied().chain(defaults.chars()).chain(
        ranges
            .iter()
            .flat_map(|&(a, b)| a..=b)
            .filter_map(char::from_u32),
    ) {
        if !seen.insert(c) || c.is_control() {
            continue;
        }
        let Some(name) = unicode_names2::name(c) else {
            continue;
        };
        if q.is_empty() || arabic(c).contains(&q) || name.to_string().to_lowercase().contains(&q) {
            results.push(c);
        }
    }
    results
}

fn label(c: char, rtl: bool) -> SharedString {
    let name = if rtl && !arabic(c).is_empty() {
        arabic(c).to_string()
    } else {
        unicode_names2::name(c)
            .map(|n| n.to_string())
            .unwrap_or_default()
    };
    format!("{c}   U+{:04X}   {name}", c as u32).into()
}

fn equation_at(lines: &[TextParagraph], caret: Option<usize>) -> Option<(usize, usize)> {
    let mut pos = 0;
    for (i, p) in lines.iter().enumerate() {
        for (j, r) in p.runs.iter().enumerate() {
            if r.equation_rtl().is_some()
                && caret.is_none_or(|at| (pos..=pos + r.text.len()).contains(&at))
            {
                return Some((i, j));
            }
            pos += r.text.len();
        }
        pos += 1;
    }
    None
}

fn insert(state: &mut State, text: &str, math: bool, rtl: bool) -> Result<()> {
    let make = |size| {
        if math {
            TextRun::equation(text, size, rtl).context("invalid equation")
        } else {
            Ok(TextRun::plain(text, size))
        }
    };
    if let Ok((id, mut lines)) = state.written(rtl) {
        if math && let Some((i, j)) = equation_at(&lines, state.part.as_ref().map(|p| p.start)) {
            let old = &lines[i].runs[j];
            let mut run = make(old.font_size)?;
            run.color = old.color;
            lines[i].runs[j] = run;
            lines[i].rtl = rtl;
            return state.write_back(id, lines);
        }
        let end = part::body(&lines).len();
        let gone = state.part.clone().unwrap_or(end..end);
        let at = gone.start + text.len();
        let look = if math { Some(make(22.)?) } else { None };
        let mut next = type_text(&lines, &Typed { gone, new: text }, look)?;
        if math && end == 0 {
            next[0].rtl = rtl;
        }
        state.write_back(id, next)?;
        state.choose_part(Some(at..at));
        Ok(())
    } else {
        let mut p = TextParagraph::plain("", 24., rtl);
        p.runs[0] = make(24.)?;
        state.place_new(
            state.deck.width() * 0.55,
            state.deck.height() * 0.3,
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![p],
            },
        )
    }
}

fn preview(text: &str, rtl: bool, arabic: bool) -> Option<(Image, String)> {
    let mut p = TextParagraph::plain("", 24., rtl);
    p.runs[0] = TextRun::equation(text, 24., rtl)?;
    let mut deck = DeckSession::new_blank(SlideAspect::Custom {
        width: 600.,
        height: 152.,
    })
    .ok()?;
    deck.add_element(
        0,
        Box2::new(0., 0., 600., 152.),
        ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: vec![p],
        },
    )
    .ok()?;
    let slide = deck.to_deck().ok()?.slide(0)?;
    let speech = slide
        .paragraphs
        .iter()
        .flat_map(|p| p.equation_descriptions(arabic))
        .collect::<Vec<_>>()
        .join(" ");
    Some((image(&slide, 600).ok()?, speech))
}

#[cfg(target_arch = "wasm32")]
fn save_attachment(_: &State, _: &Path) -> Result<()> {
    bail!("Saving attachments requires a desktop filesystem")
}

#[cfg(not(target_arch = "wasm32"))]
fn save_attachment(s: &State, path: &Path) -> Result<()> {
    let (_, bytes) = s.element()?.embedded_file().context("no internal file")?;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("missing folder")?)?;
    temp.write_all(&bytes)?;
    temp.flush()?;
    s.mark.add_to(temp.path());
    temp.persist_noclobber(path)?;
    Ok(())
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let recent = Rc::new(RefCell::new(Vec::<char>::new()));
    let saved = recent.clone();
    let matches = Rc::new(RefCell::new(Vec::<char>::new()));
    let found = matches.clone();
    let weak = ui.as_weak();
    ui.on_search_symbols(move |query, category| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let chars = symbols(&query, category, &saved.borrow());
        ui.set_symbol_results(ModelRc::new(VecModel::from_iter(
            chars.iter().map(|&c| label(c, ui.get_ui_rtl())),
        )));
        ui.set_symbol_index(0);
        *found.borrow_mut() = chars;
    });
    let weak = ui.as_weak();
    ui.on_math_preview(move |text, rtl| {
        if let Some(ui) = weak.upgrade() {
            let (image, description) = preview(&text, rtl, ui.get_ui_rtl()).unwrap_or_default();
            ui.set_math_image(image);
            ui.set_math_description(description.into());
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_prepare_special(move |mode| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_read_only() || ui.get_update_installing() {
            return false;
        }
        let s = shared.borrow();
        ui.set_special_error(Default::default());
        ui.set_special_text(Default::default());
        ui.set_math_rtl(ui.get_ui_rtl());
        ui.set_trust_file(false);
        match mode {
            970 => {
                let Some((name, _)) = s.element().ok().and_then(SlideElement::embedded_file) else {
                    ui.set_error(
                        if ui.get_ui_rtl() {
                            "حدّد ملفًا مضمنًا في الشريحة."
                        } else {
                            "Select an embedded file on the slide."
                        }
                        .into(),
                    );
                    return false;
                };
                let path = crate::update::default_documents_dir(None).join(name);
                ui.set_special_text(path.to_string_lossy().as_ref().into());
            }
            971 => {
                ui.set_symbol_category(0);
                ui.invoke_search_symbols(Default::default(), 0);
            }
            972 => {
                if let Ok((_, lines)) = s.written(ui.get_ui_rtl())
                    && let Some((i, j)) = equation_at(&lines, s.part.as_ref().map(|p| p.start))
                {
                    let run = &lines[i].runs[j];
                    ui.set_special_text(run.text.as_str().into());
                    ui.set_math_rtl(run.equation_rtl().unwrap_or_default());
                }
                ui.invoke_math_preview(ui.get_special_text(), ui.get_math_rtl());
            }
            _ => return false,
        }
        true
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_apply_special(move || {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_update_installing() || ui.get_read_only() {
            return false;
        }
        let mode = ui.get_special_mode();
        let ar = ui.get_ui_rtl();
        let text = ui.get_special_text();
        if mode == 970 {
            if !ui.get_trust_file() {
                return false;
            }
            let done = save_attachment(&shared.borrow(), Path::new(text.as_str())).is_ok();
            if done {
                ui.set_told(
                    if ar {
                        "حُفظ الملف المضمّن"
                    } else {
                        "Embedded file saved"
                    }
                    .into(),
                );
            } else {
                ui.set_special_error(
                    if ar {
                        "اختر مسارًا صالحًا واسمًا جديدًا للملف."
                    } else {
                        "Choose an existing folder and a new file name."
                    }
                    .into(),
                );
            }
            return done;
        }
        let symbol = matches
            .borrow()
            .get(ui.get_symbol_index() as usize)
            .copied();
        let ok = match (mode, symbol) {
            (971, Some(c)) => update(&ui, &shared, true, |s| insert(s, &c.to_string(), false, ar)),
            (972, _) => update(&ui, &shared, true, |s| {
                insert(s, &text, true, ui.get_math_rtl())
            }),
            _ => false,
        };
        if ok
            && mode == 971
            && let Some(c) = symbol
        {
            let mut history = recent.borrow_mut();
            history.retain(|&old| old != c);
            history.insert(0, c);
            history.truncate(24);
        }
        if !ok {
            ui.set_special_error(
                if ar {
                    "تحقق من المدخلات والتحديد."
                } else {
                    "Check the input and selection."
                }
                .into(),
            );
        }
        ok
    });
    let mut_path = RefCell::new(Vec::<(f32, f32)>::new());
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_ink_event(move |kind, x, y| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_update_installing() || ui.get_read_only() || ui.get_presenting() {
            return;
        }
        let tool = ui.get_ink_tool();
        if kind == 4 {
            update(&ui, &shared, true, |s| {
                let id = s.element()?.id;
                let shape = s.deck.ink_to_shape(s.index, id)?;
                s.choose(vec![shape]);
                Ok(())
            });
            return;
        }
        let mut path = mut_path.borrow_mut();
        if kind == 0 || kind == 1 {
            path.clear();
            ui.set_ink_path(Default::default());
        }
        if kind == 0 || !(973..=976).contains(&tool) {
            return;
        }
        let point = (
            x.clamp(0., ui.get_page_width()),
            y.clamp(0., ui.get_page_height()),
        );
        if path.len() < 4096 && path.last() != Some(&point) {
            let cmd = if path.is_empty() { "M" } else { "L" };
            path.push(point);
            let mut d = ui.get_ink_path();
            d.push_str(&format!("{cmd}{:.2} {:.2}", point.0, point.1));
            ui.set_ink_path(d);
        }
        if kind != 3 {
            return;
        }
        let points = std::mem::take(&mut *path);
        drop(path);
        ui.set_ink_path(Default::default());
        update(&ui, &shared, true, |s| {
            if tool >= 975 {
                s.deck.erase_ink(s.index, &points, tool == 975)?;
                s.prune();
            } else {
                let stroke = InkStroke::pen(points, tool == 974, 0xe62432, s.deck.width());
                let id = s.deck.draw_ink(s.index, stroke)?;
                s.choose(vec![id]);
            }
            Ok(())
        });
    });
}

#[test]
fn character_names_arabic_search_and_code_points() {
    assert!(symbols("جذر", 3, &[]).contains(&'√'));
    assert!(symbols("infinity", 3, &[]).contains(&'∞'));
    assert_eq!(symbols("U+1EE00", 0, &[])[0], '𞸀');
    assert_eq!(symbols("", 7, &['π', '؟']), ['π', '؟']);
}
