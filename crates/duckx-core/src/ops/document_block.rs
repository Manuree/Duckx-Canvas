//! `document_block.set` — replace `CodeBlock` or `Markdown` payloads with burst coalescing.

use crate::ObjectId;
use crate::context::Context;
use crate::data::{CodeBlock, Document, Markdown, Payload};
use crate::ops::history::ObjectDelta;
use crate::ops::{CommittedEdit, OneShot, OpReject, OpResult};
use crate::session::Session;

/// Replaces the [`CodeBlock`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetCodeBlock {
    pub id: ObjectId,
    pub code_block: CodeBlock,
    pub coalesce: bool,
}

impl OneShot for SetCodeBlock {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(
            document.object_payload(self.id),
            Some(Payload::CodeBlock(_))
        )
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::CodeBlock(self.code_block);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::CodeBlock, self.id)
            && session.history.amend_single_payload(
                CommittedEdit::CodeBlock,
                self.id,
                after.clone(),
            )
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::CodeBlock,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::CodeBlock, self.id, self.coalesce);
        OpResult::Done(())
    }
}

/// Replaces the [`Markdown`] payload of `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SetMarkdown {
    pub id: ObjectId,
    pub markdown: Markdown,
    pub coalesce: bool,
}

impl OneShot for SetMarkdown {
    type Output = ();

    fn poll(&self, document: &Document, _context: &Context) -> bool {
        matches!(document.object_payload(self.id), Some(Payload::Markdown(_)))
    }

    fn execute(self, session: &mut Session) -> OpResult<()> {
        let Some(before) = session.document.object_payload(self.id) else {
            return OpResult::Rejected(OpReject::PollFailed);
        };
        let after = Payload::Markdown(self.markdown);
        if before == after {
            return OpResult::Done(());
        }
        if self.coalesce
            && session.matches_single_burst(CommittedEdit::Markdown, self.id)
            && session
                .history
                .amend_single_payload(CommittedEdit::Markdown, self.id, after.clone())
        {
            session.document.replace_payload(self.id, after);
            return OpResult::Done(());
        }
        if !session.document.replace_payload(self.id, after.clone()) {
            return OpResult::Rejected(OpReject::PollFailed);
        }
        session.commit(
            CommittedEdit::Markdown,
            vec![ObjectDelta::Payload {
                id: self.id,
                before,
                after,
            }],
        );
        session.set_single_burst(CommittedEdit::Markdown, self.id, self.coalesce);
        OpResult::Done(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Transform2D, Vec2};
    use crate::ops::{AddObject, NewObject};

    #[test]
    fn code_and_markdown_edits_coalesce_and_undo() {
        let mut session = Session::new(Vec2::new(800.0, 600.0));
        let OpResult::Done(code_id) = session.exec(AddObject {
            name: "Code 1".into(),
            object: NewObject::CodeBlock(CodeBlock::new("a", "rust", "a.rs")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add code");
        };
        let Payload::CodeBlock(mut cb) = session.document().object_payload(code_id).unwrap() else {
            panic!("code");
        };
        cb.set_code("ab");
        assert!(
            session
                .exec(SetCodeBlock {
                    id: code_id,
                    code_block: cb.clone(),
                    coalesce: true
                })
                .is_done()
        );
        cb.set_code("abc");
        assert!(
            session
                .exec(SetCodeBlock {
                    id: code_id,
                    code_block: cb,
                    coalesce: true
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 2);
        assert!(session.undo());
        let Payload::CodeBlock(undone) = session.document().object_payload(code_id).unwrap() else {
            panic!("code");
        };
        assert_eq!(undone.code.as_ref(), "a");

        let OpResult::Done(md_id) = session.exec(AddObject {
            name: "Markdown 1".into(),
            object: NewObject::Markdown(Markdown::new("# Hi", "note.md")),
            transform: Transform2D::IDENTITY,
            parent: None,
        }) else {
            panic!("add md");
        };
        let Payload::Markdown(mut md) = session.document().object_payload(md_id).unwrap() else {
            panic!("md");
        };
        md.set_markdown("# Hello");
        assert!(
            session
                .exec(SetMarkdown {
                    id: md_id,
                    markdown: md.clone(),
                    coalesce: true
                })
                .is_done()
        );
        md.set_markdown("# Hello!");
        assert!(
            session
                .exec(SetMarkdown {
                    id: md_id,
                    markdown: md,
                    coalesce: true
                })
                .is_done()
        );
        assert_eq!(session.history().len(), 3);
        assert!(session.undo());
        let Payload::Markdown(undone_md) = session.document().object_payload(md_id).unwrap() else {
            panic!("md");
        };
        assert_eq!(undone_md.markdown.as_ref(), "# Hi");
    }
}
