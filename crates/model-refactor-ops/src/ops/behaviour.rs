//! Reference evidence and the behaviour-preservation verdict (design §4.4):
//! `true` only when resolved (SCIP or frontend) references all follow the
//! entity, the language is not reflective for the operator and no body
//! fingerprint changed beyond what the step explains.

use model_core::{Provenance, Value};

use super::cx::DetectCx;
use super::types::{Evidence, Side, Tri};
use crate::props;

/// How the references of the entities of a step fared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefStats {
    pub strong_total: usize,
    pub strong_retargeted: usize,
    pub strong_lost: usize,
    pub weak_total: usize,
    pub weak_retargeted: usize,
}

fn strong(p: Provenance) -> bool {
    matches!(p, Provenance::Scip | Provenance::Frontend)
}

/// For each `(before, after)` pair: every referrer of `before` that still
/// exists in `after` must reference `after`.
pub fn references(cx: &DetectCx<'_>, pairs: &[(String, String)]) -> RefStats {
    let mut s = RefStats::default();
    for (b, a) in pairs {
        for r in cx.before.incoming(b, None) {
            let image = cx
                .state
                .pairs
                .get(r.other)
                .cloned()
                .unwrap_or_else(|| cx.state.rewrite(r.other));
            if cx.after.entity(&image).is_none() {
                continue;
            }
            let kept = cx.after.incoming(a, Some(r.kind)).any(|x| x.other == image);
            if strong(r.provenance) {
                s.strong_total += 1;
                s.strong_retargeted += usize::from(kept);
                s.strong_lost += usize::from(!kept);
            } else {
                s.weak_total += 1;
                s.weak_retargeted += usize::from(kept);
            }
        }
    }
    s
}

impl RefStats {
    /// Evidence lines: resolved references are `scip`, name-matched ones
    /// `tree_sitter` (which makes a step approximate).
    pub fn evidence(&self) -> Vec<Evidence> {
        let mut out = Vec::new();
        if self.strong_total > 0 {
            out.push(
                Evidence::counted(
                    "references_retargeted",
                    self.strong_retargeted,
                    self.strong_total,
                )
                .with_provenance(Provenance::Scip),
            );
        }
        if self.weak_total > 0 {
            out.push(
                Evidence::counted("callers_retargeted", self.weak_retargeted, self.weak_total)
                    .with_provenance(Provenance::TreeSitter),
            );
        }
        out
    }
}

fn int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Int(i)) => Some(*i),
        _ => None,
    }
}

/// A fingerprint that differs between matched bodies (`modulo_names` pairs
/// compare the identifier-normalised fingerprint too).
pub fn fingerprint_changed(
    cx: &DetectCx<'_>,
    pairs: &[(String, String)],
    modulo_names: bool,
) -> bool {
    pairs.iter().any(|(b, a)| {
        let (Some(x), Some(y)) = (cx.before.entity(b), cx.after.entity(a)) else {
            return false;
        };
        match (int(x.props.get(props::FP)), int(y.props.get(props::FP))) {
            (Some(p), Some(q)) if p != q => {
                !(modulo_names
                    && int(x.props.get(props::FPN)).is_some()
                    && int(x.props.get(props::FPN)) == int(y.props.get(props::FPN)))
            }
            _ => false,
        }
    })
}

/// The verdict for one step: `pairs` are the entities it moved or renamed
/// (container and content), `op` is checked against the profile's
/// `reflective` table through the language of the first entity.
pub fn verdict(
    cx: &DetectCx<'_>,
    op: &str,
    pairs: &[(String, String)],
    modulo_names: bool,
) -> (Tri, String) {
    let language = pairs
        .first()
        .and_then(|(b, _)| cx.facts(Side::Before).entity(b))
        .and_then(|e| e.language);
    let reflective = cx.profiles.get(language).reflective_for(op);
    let stats = references(cx, pairs);
    if stats.strong_lost > 0 {
        return (
            Tri::False,
            format!(
                "{} resolved reference(s) no longer reach the entity",
                stats.strong_lost
            ),
        );
    }
    if fingerprint_changed(cx, pairs, modulo_names) {
        return (
            Tri::False,
            "a body fingerprint changed beyond what the step explains".to_string(),
        );
    }
    if reflective {
        return (
            Tri::Unknown,
            format!("the language is reflective for `{op}` (string or dynamic dispatch)"),
        );
    }
    if stats.strong_total > 0 {
        return (
            Tri::True,
            format!(
                "{} resolved reference(s) all follow the entity",
                stats.strong_total
            ),
        );
    }
    let reason = if stats.weak_total > 0 {
        "references are tree_sitter only (name-matched), not proof"
    } else {
        "no resolved reference to check (importers and callers are not resolved)"
    };
    (Tri::Unknown, reason.to_string())
}
