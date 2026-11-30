//! Local drafts of modal forms (#170).
//!
//! A dialog's input used to live only in signals, so a reload (the update
//! banner invites one), a closed tab or an in-app navigation dropped it
//! without a word. The person editor now keeps what was typed on this
//! device, under the same rules as the node editor's drafts (#161): keyed
//! by user, wiped on logout ([`crate::save_watch::is_draft_key`]), stamped
//! and expired after [`crate::save_watch::DRAFT_TTL_MS`]. The keys and the
//! restore decision are pure, so they live here where they are tested.
//!
//! These drafts hold third parties' contact details. They never leave the
//! device, and the rules above bound how long they stay on it.

use serde::{Deserialize, Serialize};

use crate::company::CompanyInput;
use crate::id::{CompanyId, NodeId, PersonId};
use crate::person::PersonInput;
use crate::person_carry::CarryReport;

/// `localStorage` key prefix for modal-form drafts. Logout removes every
/// key with this prefix.
pub const FORM_DRAFT_PREFIX: &str = "ember_trove_form_draft:";

/// Which person dialog a draft belongs to. Each opening point has its own
/// draft, so a person half-typed on one node is never offered on another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonForm {
    /// "New person" on the People page.
    New,
    /// "Create “…”" in a node's People section: the person plus the
    /// membership's Role and Note.
    NewOnNode(NodeId),
    /// "Edit person" on a person's card.
    Edit(PersonId),
}

impl PersonForm {
    /// Storage key of `subject`'s draft of this dialog.
    pub fn key(&self, subject: &str) -> String {
        match self {
            Self::New => format!("{FORM_DRAFT_PREFIX}{subject}:person:new"),
            Self::NewOnNode(n) => format!("{FORM_DRAFT_PREFIX}{subject}:person:new:node:{n}"),
            Self::Edit(p) => format!("{FORM_DRAFT_PREFIX}{subject}:person:{p}"),
        }
    }
}

/// Details typed for a new person and added to this dialog for review
/// (S8b, `person_carry`): what was added, and which new-person input it
/// came from, so that input's own draft can be dropped once this one is
/// saved, and only if it is still that input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Carried {
    /// `person_carry::person_fingerprint` of the new-person dialog's input.
    pub source_fp: u64,
    pub report: CarryReport,
    /// The additions went on top of an unsaved edit of this person that
    /// the device had kept, not on the person as saved. The review says
    /// so: Save writes that edit too, and Discard drops it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_kept_edit: bool,
}

/// What a person dialog held when the page went away.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PersonFormDraft {
    pub person: PersonInput,
    /// The membership's Role and Note ([`PersonForm::NewOnNode`] only).
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub note: String,
    /// The values the dialog opened with. For an edit, that is the saved
    /// person, so a restore can say when the card changed since.
    #[serde(default)]
    pub base: PersonInput,
    /// When the draft was last written (ms since the epoch); the storage
    /// layer stamps it.
    #[serde(default)]
    pub saved_at: Option<i64>,
    /// Set while the dialog reviews a carry-over (S8b). A draft written
    /// before 3.31.0 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried: Option<Carried>,
    /// The form was put onto a person changed elsewhere since
    /// ([`Self::rebased_on`], S8c). `base` is then the person as they
    /// were at that moment, so a later restore would no longer see the
    /// change: this keeps the notice, which says to check the lists and
    /// the notes, across a reload.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebased: bool,
}

/// What the dialog does with a stored draft when it mounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormRecovery {
    /// Nothing in it that the dialog wouldn't start with: drop it silently.
    Discard,
    /// Reopen the dialog with the draft and say so. `changed` is true when
    /// the person was saved with other values after the draft was taken.
    /// The dialog then opens with [`PersonFormDraft::rebased_on`], never
    /// with the draft as it is: saving that would replace the change.
    Offer { changed: bool },
}

impl PersonFormDraft {
    /// Parse a stored draft. Corrupt payloads are treated as "no draft".
    pub fn parse(raw: &str) -> Option<Self> {
        serde_json::from_str(raw).ok()
    }

    /// Whether the dialog holds anything beyond what it opened with. A
    /// clean dialog keeps no draft, so closing or reloading it changes
    /// nothing (#170, "keep the healthy paths").
    pub fn is_dirty(&self) -> bool {
        self.person != self.base || !self.role.trim().is_empty() || !self.note.trim().is_empty()
    }

    /// Decide the fate of this draft now that the dialog would open with
    /// `current` (the saved person for an edit, the prefill otherwise).
    pub fn recovery(&self, current: &PersonInput) -> FormRecovery {
        let membership_blank = self.role.trim().is_empty() && self.note.trim().is_empty();
        if self.person == *current && membership_blank {
            // The edit was saved after all, or there was never one.
            return FormRecovery::Discard;
        }
        FormRecovery::Offer {
            changed: self.base != *current,
        }
    }

    /// What this draft holds, put onto the person as they are now
    /// (`current`): each field the draft left as it found it takes the
    /// current value, and each field it changed keeps what was typed.
    ///
    /// For a draft offered again after the person was changed elsewhere
    /// (`FormRecovery::Offer { changed: true }`). The draft holds the
    /// whole form as it was read. Offered as it is and saved, it writes
    /// every field back: after a merge that takes away the addresses,
    /// the company and the notes line the merge added, when all that was
    /// typed may have been a position (S8c; a merge has no undo).
    ///
    /// A list counts as one field: a list the draft changed is kept as
    /// typed, whole. The form says so.
    #[must_use]
    pub fn rebased_on(&self, current: &PersonInput) -> PersonInput {
        fn pick<T: PartialEq + Clone>(typed: &T, read: &T, now: &T) -> T {
            if typed == read {
                now.clone()
            } else {
                typed.clone()
            }
        }
        let (typed, read) = (&self.person, &self.base);
        PersonInput {
            display_name: pick(
                &typed.display_name,
                &read.display_name,
                &current.display_name,
            ),
            company: pick(&typed.company, &read.company, &current.company),
            position: pick(&typed.position, &read.position, &current.position),
            emails: pick(&typed.emails, &read.emails, &current.emails),
            phones: pick(&typed.phones, &read.phones, &current.phones),
            addresses: pick(&typed.addresses, &read.addresses, &current.addresses),
            notes: pick(&typed.notes, &read.notes, &current.notes),
            // A draft from before S11b has none in either: it takes theirs.
            birthday: pick(&typed.birthday, &read.birthday, &current.birthday),
        }
    }
}

/// Which company dialog a draft belongs to (S10a).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanyForm {
    /// "New company" on the Companies page.
    New,
    /// "Edit company" on a company's page.
    Edit(CompanyId),
}

impl CompanyForm {
    /// Storage key of `subject`'s draft of this dialog. Under
    /// [`FORM_DRAFT_PREFIX`], so logout wipes it and the startup sweep
    /// expires it.
    pub fn key(&self, subject: &str) -> String {
        match self {
            Self::New => format!("{FORM_DRAFT_PREFIX}{subject}:company:new"),
            Self::Edit(c) => format!("{FORM_DRAFT_PREFIX}{subject}:company:{c}"),
        }
    }
}

/// What a company dialog held when the page went away. A company's
/// contact details and key links: it never leaves the device, and is
/// bounded like every other draft.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CompanyFormDraft {
    pub company: CompanyInput,
    /// The values the dialog opened with: for an edit, the saved company.
    #[serde(default)]
    pub base: CompanyInput,
    /// Stamped by the storage layer (ms since the epoch).
    #[serde(default)]
    pub saved_at: Option<i64>,
    /// The form was put onto a company changed elsewhere since
    /// ([`Self::rebased_on`]); kept so a reload still says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebased: bool,
}

impl CompanyFormDraft {
    /// Parse a stored draft. Corrupt payloads are treated as "no draft".
    pub fn parse(raw: &str) -> Option<Self> {
        serde_json::from_str(raw).ok()
    }

    /// Whether the dialog holds anything beyond what it opened with.
    pub fn is_dirty(&self) -> bool {
        self.company != self.base
    }

    /// The fate of this draft now that the dialog would open with
    /// `current` (the saved company for an edit, nothing for a new one).
    pub fn recovery(&self, current: &CompanyInput) -> FormRecovery {
        if self.company == *current {
            return FormRecovery::Discard;
        }
        FormRecovery::Offer {
            changed: self.base != *current,
        }
    }

    /// What this draft holds, put onto the company as it is now: a field
    /// the draft left as it found it takes the current value, a field it
    /// changed keeps what was typed. A list counts as one field.
    ///
    /// The save carries the version the page read last, so a kept form
    /// offered as it was read would pass the version check and write
    /// every field back over a change made elsewhere (the lesson of
    /// [`PersonFormDraft::rebased_on`]).
    #[must_use]
    pub fn rebased_on(&self, current: &CompanyInput) -> CompanyInput {
        fn pick<T: PartialEq + Clone>(typed: &T, read: &T, now: &T) -> T {
            if typed == read {
                now.clone()
            } else {
                typed.clone()
            }
        }
        let (t, r, n) = (&self.company, &self.base, current);
        CompanyInput {
            name: pick(&t.name, &r.name, &n.name),
            legal_name: pick(&t.legal_name, &r.legal_name, &n.legal_name),
            alternate_names: pick(&t.alternate_names, &r.alternate_names, &n.alternate_names),
            website: pick(&t.website, &r.website, &n.website),
            industry: pick(&t.industry, &r.industry, &n.industry),
            description: pick(&t.description, &r.description, &n.description),
            emails: pick(&t.emails, &r.emails, &n.emails),
            phones: pick(&t.phones, &r.phones, &n.phones),
            addresses: pick(&t.addresses, &r.addresses, &n.addresses),
            time_zone: pick(&t.time_zone, &r.time_zone, &n.time_zone),
            key_links: pick(&t.key_links, &r.key_links, &n.key_links),
            body: pick(&t.body, &r.body, &n.body),
        }
    }
}

#[cfg(test)]
mod company_tests {
    use super::*;
    use crate::company::KeyLink;
    use crate::save_watch::{Sweep, is_draft_key, sweep};

    fn named(n: &str) -> CompanyInput {
        CompanyInput {
            name: n.to_string(),
            ..Default::default()
        }
    }

    /// Logout and the startup sweep find a company draft like any other,
    /// and each dialog has its own, per account.
    #[test]
    fn a_company_draft_is_keyed_per_account_and_dialog_and_is_swept() {
        let id = CompanyId(uuid::Uuid::from_u128(7));
        let keys = [
            CompanyForm::New.key("alice"),
            CompanyForm::Edit(id).key("alice"),
            CompanyForm::New.key("bob"),
            PersonForm::New.key("alice"),
        ];
        for (i, a) in keys.iter().enumerate() {
            assert!(is_draft_key(a), "{a}");
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
        // The sweep stamps an unstamped draft and keeps its fields.
        let raw = serde_json::to_string(&CompanyFormDraft {
            company: named("Acme"),
            ..Default::default()
        })
        .expect("json");
        let Sweep::Stamp(stamped) = sweep(&raw, 1_000) else {
            panic!("an unstamped draft is stamped");
        };
        let back = CompanyFormDraft::parse(&stamped).expect("parses");
        assert_eq!(back.company, named("Acme"));
        assert_eq!(back.saved_at, Some(1_000));
        assert!(CompanyFormDraft::parse("not json").is_none());
    }

    #[test]
    fn a_clean_dialog_keeps_no_draft_and_a_saved_one_is_dropped() {
        let clean = CompanyFormDraft {
            company: named("Acme"),
            base: named("Acme"),
            ..Default::default()
        };
        assert!(!clean.is_dirty());
        let typed = CompanyFormDraft {
            company: named("Acme Ltd"),
            base: named("Acme"),
            ..Default::default()
        };
        assert!(typed.is_dirty());
        // Saved after all: nothing to offer.
        assert_eq!(typed.recovery(&named("Acme Ltd")), FormRecovery::Discard);
        assert_eq!(
            typed.recovery(&named("Acme")),
            FormRecovery::Offer { changed: false }
        );
        assert_eq!(
            typed.recovery(&named("Acme Corp")),
            FormRecovery::Offer { changed: true }
        );
    }

    /// A kept edit offered over a company changed elsewhere carries only
    /// what was typed: the rest is as the company is now.
    #[test]
    fn a_draft_is_put_onto_the_company_as_it_is_now() {
        let link = |label: &str| KeyLink {
            label: label.into(),
            url: "https://example.com".into(),
        };
        let read = CompanyInput {
            industry: Some("Logistics".into()),
            key_links: vec![link("Payroll")],
            ..named("Acme")
        };
        // Only the description was typed.
        let draft = CompanyFormDraft {
            company: CompanyInput {
                description: Some("Ships anvils.".into()),
                ..read.clone()
            },
            base: read,
            ..Default::default()
        };
        // Elsewhere: a new name, a second key link, the industry cleared.
        let now = CompanyInput {
            key_links: vec![link("Payroll"), link("Help desk")],
            body: Some("Notes.".into()),
            ..named("Acme Corp")
        };
        assert_eq!(
            draft.rebased_on(&now),
            CompanyInput {
                description: Some("Ships anvils.".into()),
                ..now.clone()
            }
        );
        // A field typed here wins over the change, whole.
        let both = CompanyFormDraft {
            company: named("Acme Typed"),
            base: named("Acme"),
            ..Default::default()
        };
        assert_eq!(both.rebased_on(&now).name, "Acme Typed");
        assert_eq!(both.rebased_on(&now).key_links, now.key_links);
        // A list changed here and elsewhere is kept as typed, whole.
        let list = CompanyFormDraft {
            company: CompanyInput {
                key_links: vec![link("Payroll"), link("Typed")],
                ..named("Acme")
            },
            base: CompanyInput {
                key_links: vec![link("Payroll")],
                ..named("Acme")
            },
            ..Default::default()
        };
        assert_eq!(
            list.rebased_on(&now).key_links,
            vec![link("Payroll"), link("Typed")]
        );
        // All that was typed is what it holds now: nothing left to offer.
        let same = CompanyFormDraft {
            company: named("Acme Corp"),
            base: named("Acme"),
            ..Default::default()
        };
        let onto = CompanyInput {
            name: "Acme Corp".into(),
            ..Default::default()
        };
        assert_eq!(same.rebased_on(&onto), onto);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_watch::{Sweep, is_draft_key, sweep};

    fn named(n: &str) -> PersonInput {
        PersonInput {
            display_name: n.to_string(),
            ..Default::default()
        }
    }

    /// S8c: a draft offered again over a person changed since carries
    /// only what was typed. What it did not touch is as the person is now.
    #[test]
    fn a_draft_is_put_onto_the_person_as_they_are_now() {
        use crate::person::ContactPoint;
        let email = |v: &str| ContactPoint {
            label: String::new(),
            value: v.to_string(),
            preferred: false,
        };
        let read = PersonInput {
            display_name: "Ada".into(),
            emails: vec![email("ada@example.com")],
            ..Default::default()
        };
        // Only a position was typed.
        let draft = PersonFormDraft {
            person: PersonInput {
                position: Some("Analyst".into()),
                ..read.clone()
            },
            base: read.clone(),
            ..Default::default()
        };
        // Meanwhile someone was merged into her.
        let now = PersonInput {
            display_name: "Ada".into(),
            company: Some("Initech".into()),
            emails: vec![email("ada@example.com"), email("abe@example.com")],
            notes: Some("Merged in: name \u{201c}Abe\u{201d}.".into()),
            ..Default::default()
        };
        assert_eq!(draft.recovery(&now), FormRecovery::Offer { changed: true });
        assert_eq!(
            draft.rebased_on(&now),
            PersonInput {
                position: Some("Analyst".into()),
                ..now.clone()
            }
        );
        // A list that was changed is kept as typed, whole.
        let draft = PersonFormDraft {
            person: PersonInput {
                emails: vec![email("ada@example.com"), email("typed@example.com")],
                ..read.clone()
            },
            base: read.clone(),
            ..Default::default()
        };
        let rebased = draft.rebased_on(&now);
        assert_eq!(rebased.emails.len(), 2);
        assert_eq!(rebased.emails[1].value, "typed@example.com");
        assert_eq!(rebased.company, now.company);
        assert_eq!(rebased.notes, now.notes);
        // Nothing changed elsewhere: the draft as it is.
        assert_eq!(draft.rebased_on(&read), draft.person);
    }

    #[test]
    fn keys_are_per_user_and_per_dialog_and_logout_wipes_them() {
        let node = NodeId::new();
        let person = PersonId::new();
        let keys = [
            PersonForm::New.key("sub-a"),
            PersonForm::NewOnNode(node).key("sub-a"),
            PersonForm::Edit(person).key("sub-a"),
            PersonForm::New.key("sub-b"),
        ];
        for (i, a) in keys.iter().enumerate() {
            assert!(is_draft_key(a), "logout must wipe {a}");
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_ne!(
            PersonForm::NewOnNode(node).key("s"),
            PersonForm::NewOnNode(NodeId::new()).key("s"),
            "a draft on one node is never offered on another"
        );
    }

    #[test]
    fn a_clean_dialog_is_not_dirty() {
        let base = named("Ada");
        let d = PersonFormDraft {
            person: base.clone(),
            base,
            ..Default::default()
        };
        assert!(!d.is_dirty());
    }

    #[test]
    fn typed_fields_or_membership_make_it_dirty() {
        let d = PersonFormDraft {
            person: named("Ada"),
            ..Default::default()
        };
        assert!(d.is_dirty());
        let d = PersonFormDraft {
            role: "Sponsor".into(),
            ..Default::default()
        };
        assert!(d.is_dirty());
        let d = PersonFormDraft {
            note: "  ".into(),
            ..Default::default()
        };
        assert!(!d.is_dirty(), "whitespace alone is nothing to keep");
    }

    #[test]
    fn a_draft_matching_the_saved_person_is_discarded() {
        let d = PersonFormDraft {
            person: named("Ada Lovelace"),
            base: named("Ada"),
            ..Default::default()
        };
        assert_eq!(d.recovery(&named("Ada Lovelace")), FormRecovery::Discard);
    }

    #[test]
    fn an_edit_on_an_unchanged_person_is_offered_plainly() {
        let d = PersonFormDraft {
            person: named("Ada Lovelace"),
            base: named("Ada"),
            ..Default::default()
        };
        assert_eq!(
            d.recovery(&named("Ada")),
            FormRecovery::Offer { changed: false }
        );
    }

    #[test]
    fn an_edit_on_a_person_changed_since_says_so() {
        let d = PersonFormDraft {
            person: named("Ada Lovelace"),
            base: named("Ada"),
            ..Default::default()
        };
        assert_eq!(
            d.recovery(&named("Ada King")),
            FormRecovery::Offer { changed: true }
        );
    }

    #[test]
    fn membership_alone_is_offered() {
        let d = PersonFormDraft {
            role: "Sponsor".into(),
            ..Default::default()
        };
        assert_eq!(
            d.recovery(&PersonInput::default()),
            FormRecovery::Offer { changed: false }
        );
    }

    #[test]
    fn parse_round_trips_and_rejects_garbage() {
        let d = PersonFormDraft {
            person: named("Ada"),
            role: "Sponsor".into(),
            note: "met at the fair".into(),
            base: PersonInput::default(),
            saved_at: Some(1_800_000_000_000),
            carried: None,
            rebased: false,
        };
        let json = serde_json::to_string(&d).expect("serialize");
        // An ordinary draft is stored as it always was.
        assert!(!json.contains("carried"), "{json}");
        assert!(!json.contains("rebased"), "{json}");
        assert_eq!(PersonFormDraft::parse(&json), Some(d.clone()));
        // One put onto a person changed since says so after a reload too.
        let rebased = PersonFormDraft { rebased: true, ..d };
        let json = serde_json::to_string(&rebased).expect("serialize");
        assert_eq!(PersonFormDraft::parse(&json), Some(rebased));
        assert_eq!(PersonFormDraft::parse("{not json"), None);
    }

    /// S8b: a dialog reviewing a carry-over keeps its report across a
    /// reload, and the startup sweep, which rewrites drafts, keeps it too.
    #[test]
    fn a_carry_over_under_review_survives_storage() {
        let report = CarryReport {
            typed_name: "A. Lovelace".into(),
            emails: vec!["ada@home.example".into()],
            ..CarryReport::default()
        };
        let d = PersonFormDraft {
            person: named("Ada Lovelace"),
            base: named("Ada"),
            saved_at: Some(1_800_000_000_000),
            carried: Some(Carried {
                source_fp: 42,
                report,
                on_kept_edit: true,
            }),
            ..Default::default()
        };
        let json = serde_json::to_string(&d).expect("serialize");
        assert_eq!(PersonFormDraft::parse(&json), Some(d.clone()));
        assert_eq!(sweep(&json, 1_800_000_000_001), Sweep::Keep);
        // A draft from before the field reads, with none.
        let old = r#"{"person":{"display_name":"Ada"},"saved_at":1800000000000}"#;
        assert_eq!(PersonFormDraft::parse(old).and_then(|d| d.carried), None);
    }

    #[test]
    fn the_startup_sweep_expires_form_drafts_like_editor_drafts() {
        let old = PersonFormDraft {
            person: named("Ada"),
            saved_at: Some(0),
            ..Default::default()
        };
        let json = serde_json::to_string(&old).expect("serialize");
        assert_eq!(
            sweep(&json, crate::save_watch::DRAFT_TTL_MS + 1),
            Sweep::Expire
        );
    }
}
