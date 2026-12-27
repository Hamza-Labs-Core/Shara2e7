// SPDX-License-Identifier: MPL-2.0
use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub author: String,
    pub text: String,
    pub created: String,
    pub(crate) key: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comment {
    pub post: Message,
    pub replies: Vec<Message>,
    pub resolved: bool,
    /// CSS pixels from the top left of the slide, independent of UI direction.
    pub x: f32,
    pub y: f32,
    pub(crate) classic: bool,
}

impl Comment {
    pub fn messages(&self) -> impl Iterator<Item = &Message> {
        std::iter::once(&self.post).chain(&self.replies)
    }
}

fn size(list: &[Comment]) -> usize {
    list.iter()
        .flat_map(Comment::messages)
        .map(|m| 128 + m.author.len() + m.text.len() + m.key.len() + m.created.len())
        .sum()
}

impl EditableSlide {
    pub(super) fn comment_bytes(&self) -> usize {
        self.comments.as_ref().map_or(0, |list| size(list))
    }
}

impl Message {
    fn new(author: &str, text: &str) -> Result<Self> {
        ensure!(
            !author.trim().is_empty() && author.len() <= 512,
            "invalid comment author"
        );
        validate(text)?;
        Ok(Self {
            author: author.trim().into(),
            text: text.into(),
            created: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            key: String::new(),
        })
    }
}

fn validate(text: &str) -> Result<()> {
    ensure!(
        !text.trim().is_empty() && text.len() <= MAX_SLIDE_NOTES_BYTES,
        "invalid comment text"
    );
    Ok(())
}

impl DeckSession {
    pub fn comments(&self, index: usize) -> &[Comment] {
        let Some(slide) = self.slide(index) else {
            return &[];
        };
        if let Some(list) = &slide.comments {
            return list;
        }
        let Some(o) = slide.origin.get() else {
            return &[];
        };
        if self
            .origin
            .as_ref()
            .is_none_or(|deck| deck.key() != o.deck.key())
        {
            return &[];
        }
        o.comments.get_or_init(|| crate::keep::comments::read(o))
    }

    pub fn comment_count(&self, index: usize) -> usize {
        self.comments(index)
            .iter()
            .map(|c| 1 + c.replies.len())
            .sum()
    }

    fn change_comments(
        &mut self,
        index: usize,
        change: impl FnOnce(&mut Vec<Comment>) -> Result<()>,
    ) -> Result<()> {
        let slide = self.slide(index).context("missing slide")?;
        let mut list = self.comments(index).to_vec();
        change(&mut list)?;
        if list == self.comments(index) {
            return Ok(());
        }
        ensure!(
            self.total_text_bytes()
                .saturating_sub(slide.comment_bytes())
                .saturating_add(size(&list))
                <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        self.push_undo();
        self.slides[index].comments = Some(Arc::new(list));
        Ok(())
    }

    pub fn add_comment(
        &mut self,
        index: usize,
        author: &str,
        text: &str,
        x: f32,
        y: f32,
    ) -> Result<()> {
        ensure!(x.is_finite() && y.is_finite(), "invalid comment position");
        let x = x.clamp(0., self.width());
        let y = y.clamp(0., self.height());
        self.change_comments(index, |list| {
            list.push(Comment {
                post: Message::new(author, text)?,
                x,
                y,
                ..Default::default()
            });
            Ok(())
        })
    }

    pub fn reply_comment(
        &mut self,
        index: usize,
        thread: usize,
        author: &str,
        text: &str,
    ) -> Result<()> {
        self.change_comments(index, |list| {
            let c = list.get_mut(thread).context("missing comment")?;
            c.replies.push(Message::new(author, text)?);
            c.classic = false;
            Ok(())
        })
    }

    pub fn resolve_comment(&mut self, index: usize, thread: usize, resolved: bool) -> Result<()> {
        self.change_comments(index, |list| {
            let c = list.get_mut(thread).context("missing comment")?;
            c.resolved = resolved;
            // Classic comments have no thread status. Promote this conversation only.
            if resolved {
                c.classic = false;
            }
            Ok(())
        })
    }

    /// Message zero is the original post, followed by its replies.
    pub fn edit_comment(
        &mut self,
        index: usize,
        thread: usize,
        message: usize,
        text: &str,
    ) -> Result<()> {
        validate(text)?;
        self.change_comments(index, |list| {
            let c = list.get_mut(thread).context("missing comment")?;
            let m = if message == 0 {
                &mut c.post
            } else {
                c.replies.get_mut(message - 1).context("missing reply")?
            };
            m.text = text.into();
            Ok(())
        })
    }

    pub fn delete_comment(&mut self, index: usize, thread: usize, message: usize) -> Result<()> {
        self.change_comments(index, |list| {
            let c = list.get_mut(thread).context("missing comment")?;
            if message == 0 {
                list.remove(thread);
            } else {
                ensure!(message <= c.replies.len(), "missing reply");
                c.replies.remove(message - 1);
            }
            Ok(())
        })
    }
}
