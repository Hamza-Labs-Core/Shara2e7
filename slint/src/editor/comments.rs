// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{CommentPin, CommentRow};
use slint::{ModelRc, VecModel};

impl State {
    pub(super) fn show_comments(&self, ui: &EditorWindow) {
        let list = self.deck.comments(self.index);
        let at = (ui.get_thread_index().max(0) as usize).min(list.len().saturating_sub(1));
        ui.set_thread_index(at as i32);
        let pins = list.iter().map(|c| CommentPin {
            x: c.x,
            y: c.y,
            resolved: c.resolved,
            author: c.post.author.as_str().into(),
        });
        ui.set_comment_pins(ModelRc::new(VecModel::from_iter(pins)));
        let rows = list
            .get(at)
            .into_iter()
            .flat_map(|c| c.messages())
            .map(|m| CommentRow {
                author: m.author.as_str().into(),
                words: m.text.as_str().into(),
                right: m
                    .text
                    .chars()
                    .find(|c| c.is_alphabetic())
                    .is_some_and(|c| matches!(c, '\u{590}'..='\u{8ff}')),
            });
        ui.set_comment_rows(ModelRc::new(VecModel::from_iter(rows)));
    }

    pub(super) fn comment_command(
        &mut self,
        ui: &EditorWindow,
        command: &str,
        row: i32,
    ) -> Result<()> {
        let index = self.index;
        let at = ui.get_thread_index().max(0) as usize;
        let author = ui.get_comment_author();
        let text = ui.get_comment_draft();
        let (ar, en) = match command {
            "next" | "previous" => {
                let forward = command == "next";
                let count = self.deck.slide_count();
                for step in 0..=count {
                    let page = (index + if forward { step } else { count - step }) % count;
                    let len = self.deck.comments(page).len();
                    if len == 0 {
                        continue;
                    }
                    let target = if step == 0 {
                        if forward && at + 1 < len {
                            at + 1
                        } else if !forward && at > 0 {
                            at - 1
                        } else {
                            continue;
                        }
                    } else if forward {
                        0
                    } else {
                        len - 1
                    };
                    if page != index {
                        self.select_slide(page);
                    }
                    ui.set_thread_index(target as i32);
                    break;
                }
                ("التعليق", "Comment")
            }
            "pin" => {
                ui.set_thread_index(row);
                ("التعليق", "Comment")
            }
            "add" => {
                let n = self.deck.comments(index).len();
                let (x, y) = self.element().map_or_else(
                    |_| {
                        let x = 32. + (n % 10) as f32 * 44.;
                        (
                            if ui.get_ui_rtl() {
                                self.deck.width() - x
                            } else {
                                x
                            },
                            32. + (n / 10 % 10) as f32 * 44.,
                        )
                    },
                    |e| (e.bounds.x + e.bounds.w, e.bounds.y),
                );
                self.deck.add_comment(index, &author, &text, x, y)?;
                ui.set_thread_index(n as i32);
                ("أُضيف التعليق", "Comment added")
            }
            "reply" => {
                self.deck.reply_comment(index, at, &author, &text)?;
                ("أُضيف الرد", "Reply added")
            }
            "edit" => {
                self.deck.edit_comment(index, at, row as usize, &text)?;
                ("حُفظ التعديل", "Changes saved")
            }
            "delete" => {
                self.deck.delete_comment(index, at, row as usize)?;
                ("تم الحذف", "Deleted")
            }
            "resolve" => {
                let done = !self
                    .deck
                    .comments(index)
                    .get(at)
                    .context("missing comment")?
                    .resolved;
                self.deck.resolve_comment(index, at, done)?;
                if done {
                    ("حُلّ التعليق", "Comment resolved")
                } else {
                    ("أُعيد فتح التعليق", "Comment reopened")
                }
            }
            _ => bail!("unknown comment action"),
        };
        // Comment buttons can leave the keyboard in the previous draft.
        // Once it is cleared, undo belongs to the action just completed.
        ui.set_comment_draft("".into());
        if command != "pin" {
            ui.invoke_focus_canvas();
        }
        ui.set_comment_mode("add".into());
        ui.set_comment_notice((if ui.get_ui_rtl() { ar } else { en }).into());
        Ok(())
    }
}
