//! Every operator of the literature catalogue (design §3.3) with the names
//! the catalogues give it, and whether this crate implements it. The alias
//! names are exact: they are what the report prints.

use super::registry;
use super::types::{Alias, Catalogue, OperatorId, RoleClass, Tier};

/// One catalogue operator.
#[derive(Debug, Clone, Copy)]
pub struct CatalogueEntry {
    pub id: OperatorId,
    pub tier: Tier,
    pub roles: &'static [RoleClass],
    pub aliases: &'static [Alias],
    /// Whether a built-in operator detects it.
    pub implemented: bool,
}

const fn alias(catalogue: Catalogue, name: &'static str, when: Option<RoleClass>) -> Alias {
    Alias {
        catalogue,
        name,
        when,
    }
}

/// `rename`.
pub const RENAME: OperatorId = OperatorId("rename");
pub(crate) static RENAME_ALIASES: [Alias; 15] = [
    alias(
        Catalogue::Fowler2,
        "Change Function Declaration",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Fowler2,
        "Rename Function",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Fowler2,
        "Rename Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Fowler2,
        "Rename Variable",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::Fowler2,
        "Rename Field",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::Opdyke,
        "change class name",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::Opdyke,
        "change member function name",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Opdyke,
        "change variable name",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Rename Class",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Rename Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Rename Attribute",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Rename Package",
        Some(RoleClass::Namespace),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Rename Parameter",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Rename Variable",
        Some(RoleClass::Variable),
    ),
    alias(Catalogue::RefDiff, "Rename", None),
];
/// `move-member`.
pub const MOVE_MEMBER: OperatorId = OperatorId("move-member");
pub(crate) static MOVE_MEMBER_ALIASES: [Alias; 6] = [
    alias(
        Catalogue::Fowler2,
        "Move Function",
        Some(RoleClass::Callable),
    ),
    alias(Catalogue::Fowler2, "Move Method", Some(RoleClass::Callable)),
    alias(Catalogue::Fowler2, "Move Field", Some(RoleClass::Variable)),
    alias(
        Catalogue::RefactoringMiner,
        "Move Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Move Attribute",
        Some(RoleClass::Variable),
    ),
    alias(Catalogue::RefDiff, "Move", None),
];
/// `move-type`.
pub const MOVE_TYPE: OperatorId = OperatorId("move-type");
pub(crate) static MOVE_TYPE_ALIASES: [Alias; 3] = [
    alias(Catalogue::Opdyke, "move class", Some(RoleClass::Type)),
    alias(
        Catalogue::RefactoringMiner,
        "Move Class",
        Some(RoleClass::Type),
    ),
    alias(Catalogue::RefDiff, "Move", None),
];
/// `move-file`.
pub const MOVE_FILE: OperatorId = OperatorId("move-file");
pub(crate) static MOVE_FILE_ALIASES: [Alias; 0] = [];
/// `move-namespace`.
pub const MOVE_NAMESPACE: OperatorId = OperatorId("move-namespace");
pub(crate) static MOVE_NAMESPACE_ALIASES: [Alias; 4] = [
    alias(
        Catalogue::RefactoringMiner,
        "Move Package",
        Some(RoleClass::Namespace),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Split Package",
        Some(RoleClass::Namespace),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Merge Package",
        Some(RoleClass::Namespace),
    ),
    alias(Catalogue::RefDiff, "Move", None),
];
/// `move-and-rename`.
pub const MOVE_AND_RENAME: OperatorId = OperatorId("move-and-rename");
pub(crate) static MOVE_AND_RENAME_ALIASES: [Alias; 4] = [
    alias(
        Catalogue::RefactoringMiner,
        "Move and Rename Class",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Move and Rename Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Move and Rename Attribute",
        Some(RoleClass::Variable),
    ),
    alias(Catalogue::RefDiff, "Move and Rename", None),
];
/// `change-signature`.
pub const CHANGE_SIGNATURE: OperatorId = OperatorId("change-signature");
pub(crate) static CHANGE_SIGNATURE_ALIASES: [Alias; 13] = [
    alias(Catalogue::Fowler2, "Change Function Declaration", None),
    alias(Catalogue::Fowler2, "Add Parameter", None),
    alias(Catalogue::Fowler2, "Remove Parameter", None),
    alias(Catalogue::Fowler2, "Change Signature", None),
    alias(Catalogue::Opdyke, "add function argument", None),
    alias(Catalogue::Opdyke, "delete function argument", None),
    alias(Catalogue::Opdyke, "reorder function arguments", None),
    alias(Catalogue::RefactoringMiner, "Add Parameter", None),
    alias(Catalogue::RefactoringMiner, "Remove Parameter", None),
    alias(Catalogue::RefactoringMiner, "Reorder Parameter", None),
    alias(Catalogue::RefactoringMiner, "Change Parameter Type", None),
    alias(Catalogue::RefactoringMiner, "Change Return Type", None),
    alias(Catalogue::RefDiff, "Change Signature", None),
];
/// `pull-up-member`.
pub const PULL_UP_MEMBER: OperatorId = OperatorId("pull-up-member");
pub(crate) static PULL_UP_MEMBER_ALIASES: [Alias; 6] = [
    alias(
        Catalogue::Fowler2,
        "Pull Up Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Fowler2,
        "Pull Up Field",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::Opdyke,
        "move member variable to superclass",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Pull Up Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Pull Up Attribute",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefDiff,
        "Pull Up Method",
        Some(RoleClass::Callable),
    ),
];
/// `push-down-member`.
pub const PUSH_DOWN_MEMBER: OperatorId = OperatorId("push-down-member");
pub(crate) static PUSH_DOWN_MEMBER_ALIASES: [Alias; 6] = [
    alias(
        Catalogue::Fowler2,
        "Push Down Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Fowler2,
        "Push Down Field",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::Opdyke,
        "move member variables to subclasses",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Push Down Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Push Down Attribute",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefDiff,
        "Push Down Method",
        Some(RoleClass::Callable),
    ),
];
/// `extract-supertype`.
pub const EXTRACT_SUPERTYPE: OperatorId = OperatorId("extract-supertype");
pub(crate) static EXTRACT_SUPERTYPE_ALIASES: [Alias; 4] = [
    alias(
        Catalogue::Fowler2,
        "Extract Superclass",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Extract Superclass",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Extract Interface",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefDiff,
        "Extract Supertype",
        Some(RoleClass::Type),
    ),
];
/// `collapse-hierarchy`.
pub const COLLAPSE_HIERARCHY: OperatorId = OperatorId("collapse-hierarchy");
pub(crate) static COLLAPSE_HIERARCHY_ALIASES: [Alias; 2] = [
    alias(
        Catalogue::Fowler2,
        "Collapse Hierarchy",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Collapse Hierarchy",
        Some(RoleClass::Type),
    ),
];
/// `extract-callable`.
pub const EXTRACT_CALLABLE: OperatorId = OperatorId("extract-callable");
pub(crate) static EXTRACT_CALLABLE_ALIASES: [Alias; 5] = [
    alias(
        Catalogue::Fowler2,
        "Extract Function",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Fowler2,
        "Extract Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Opdyke,
        "convert code segment to function",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Extract Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefDiff,
        "Extract Method/Function",
        Some(RoleClass::Callable),
    ),
];
/// `inline-callable`.
pub const INLINE_CALLABLE: OperatorId = OperatorId("inline-callable");
pub(crate) static INLINE_CALLABLE_ALIASES: [Alias; 5] = [
    alias(
        Catalogue::Fowler2,
        "Inline Function",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Fowler2,
        "Inline Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::Opdyke,
        "inline function call",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Inline Method",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefDiff,
        "Inline Method/Function",
        Some(RoleClass::Callable),
    ),
];
/// `extract-and-move-callable`.
pub const EXTRACT_AND_MOVE_CALLABLE: OperatorId = OperatorId("extract-and-move-callable");
pub(crate) static EXTRACT_AND_MOVE_CALLABLE_ALIASES: [Alias; 1] = [alias(
    Catalogue::RefactoringMiner,
    "Extract and Move Method",
    Some(RoleClass::Callable),
)];
/// `move-and-inline-callable`.
pub const MOVE_AND_INLINE_CALLABLE: OperatorId = OperatorId("move-and-inline-callable");
pub(crate) static MOVE_AND_INLINE_CALLABLE_ALIASES: [Alias; 1] = [alias(
    Catalogue::RefactoringMiner,
    "Move and Inline Method",
    Some(RoleClass::Callable),
)];
/// `extract-type`.
pub const EXTRACT_TYPE: OperatorId = OperatorId("extract-type");
pub(crate) static EXTRACT_TYPE_ALIASES: [Alias; 3] = [
    alias(Catalogue::Fowler2, "Extract Class", Some(RoleClass::Type)),
    alias(
        Catalogue::RefactoringMiner,
        "Extract Class",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Extract Subclass",
        Some(RoleClass::Type),
    ),
];
/// `inline-type`.
pub const INLINE_TYPE: OperatorId = OperatorId("inline-type");
pub(crate) static INLINE_TYPE_ALIASES: [Alias; 2] = [
    alias(Catalogue::Fowler2, "Inline Class", Some(RoleClass::Type)),
    alias(
        Catalogue::RefactoringMiner,
        "Merge Class",
        Some(RoleClass::Type),
    ),
];
/// `change-declared-type`.
pub const CHANGE_DECLARED_TYPE: OperatorId = OperatorId("change-declared-type");
pub(crate) static CHANGE_DECLARED_TYPE_ALIASES: [Alias; 6] = [
    alias(Catalogue::Opdyke, "change type", None),
    alias(
        Catalogue::RefactoringMiner,
        "Change Attribute Type",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Change Parameter Type",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Change Variable Type",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Change Return Type",
        Some(RoleClass::Callable),
    ),
    alias(Catalogue::RefDiff, "Convert Type", None),
];
/// `change-modifier`.
pub const CHANGE_MODIFIER: OperatorId = OperatorId("change-modifier");
pub(crate) static CHANGE_MODIFIER_ALIASES: [Alias; 10] = [
    alias(Catalogue::Opdyke, "change access control mode", None),
    alias(
        Catalogue::RefactoringMiner,
        "Change Method Access Modifier",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Change Attribute Access Modifier",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Change Class Access Modifier",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Add Method Modifier",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Add Attribute Modifier",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Add Class Modifier",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Method Modifier",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Attribute Modifier",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Class Modifier",
        Some(RoleClass::Type),
    ),
];
/// `change-annotation`.
pub const CHANGE_ANNOTATION: OperatorId = OperatorId("change-annotation");
pub(crate) static CHANGE_ANNOTATION_ALIASES: [Alias; 15] = [
    alias(
        Catalogue::RefactoringMiner,
        "Add Method Annotation",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Add Attribute Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Add Class Annotation",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Add Parameter Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Add Variable Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Method Annotation",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Attribute Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Class Annotation",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Parameter Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Remove Variable Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Modify Method Annotation",
        Some(RoleClass::Callable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Modify Attribute Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Modify Class Annotation",
        Some(RoleClass::Type),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Modify Parameter Annotation",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Modify Variable Annotation",
        Some(RoleClass::Variable),
    ),
];
/// `change-supertype`.
pub const CHANGE_SUPERTYPE: OperatorId = OperatorId("change-supertype");
pub(crate) static CHANGE_SUPERTYPE_ALIASES: [Alias; 1] = [alias(
    Catalogue::Opdyke,
    "change superclass",
    Some(RoleClass::Type),
)];
/// `encapsulate-field`.
pub const ENCAPSULATE_FIELD: OperatorId = OperatorId("encapsulate-field");
pub(crate) static ENCAPSULATE_FIELD_ALIASES: [Alias; 4] = [
    alias(
        Catalogue::Fowler2,
        "Encapsulate Variable",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::Fowler2,
        "Encapsulate Field",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::Opdyke,
        "abstract access to member variable",
        Some(RoleClass::Variable),
    ),
    alias(
        Catalogue::RefactoringMiner,
        "Encapsulate Attribute",
        Some(RoleClass::Variable),
    ),
];
/// `introduce-parameter-object`.
pub const INTRODUCE_PARAMETER_OBJECT: OperatorId = OperatorId("introduce-parameter-object");
pub(crate) static INTRODUCE_PARAMETER_OBJECT_ALIASES: [Alias; 1] = [alias(
    Catalogue::Fowler2,
    "Introduce Parameter Object",
    None,
)];

/// Every operator of §3.3, in table order.
pub fn catalogue() -> Vec<CatalogueEntry> {
    let implemented = registry::builtin_ids();
    let entry = |id: OperatorId,
                 tier: Tier,
                 roles: &'static [RoleClass],
                 aliases: &'static [Alias]| CatalogueEntry {
        id,
        tier,
        roles,
        aliases,
        implemented: implemented.contains(&id),
    };
    vec![
        entry(
            RENAME,
            Tier::One,
            &[
                RoleClass::Type,
                RoleClass::Callable,
                RoleClass::Variable,
                RoleClass::Namespace,
            ],
            &RENAME_ALIASES,
        ),
        entry(
            MOVE_MEMBER,
            Tier::One,
            &[RoleClass::Callable, RoleClass::Variable],
            &MOVE_MEMBER_ALIASES,
        ),
        entry(MOVE_TYPE, Tier::One, &[RoleClass::Type], &MOVE_TYPE_ALIASES),
        entry(MOVE_FILE, Tier::One, &[RoleClass::File], &MOVE_FILE_ALIASES),
        entry(
            MOVE_NAMESPACE,
            Tier::One,
            &[RoleClass::Namespace],
            &MOVE_NAMESPACE_ALIASES,
        ),
        entry(
            MOVE_AND_RENAME,
            Tier::One,
            &[
                RoleClass::Type,
                RoleClass::Callable,
                RoleClass::Variable,
                RoleClass::Namespace,
            ],
            &MOVE_AND_RENAME_ALIASES,
        ),
        entry(
            CHANGE_SIGNATURE,
            Tier::One,
            &[RoleClass::Callable],
            &CHANGE_SIGNATURE_ALIASES,
        ),
        entry(
            PULL_UP_MEMBER,
            Tier::One,
            &[RoleClass::Callable, RoleClass::Variable],
            &PULL_UP_MEMBER_ALIASES,
        ),
        entry(
            PUSH_DOWN_MEMBER,
            Tier::One,
            &[RoleClass::Callable, RoleClass::Variable],
            &PUSH_DOWN_MEMBER_ALIASES,
        ),
        entry(
            EXTRACT_SUPERTYPE,
            Tier::One,
            &[RoleClass::Type],
            &EXTRACT_SUPERTYPE_ALIASES,
        ),
        entry(
            COLLAPSE_HIERARCHY,
            Tier::One,
            &[RoleClass::Type],
            &COLLAPSE_HIERARCHY_ALIASES,
        ),
        entry(
            EXTRACT_CALLABLE,
            Tier::Two,
            &[RoleClass::Callable],
            &EXTRACT_CALLABLE_ALIASES,
        ),
        entry(
            INLINE_CALLABLE,
            Tier::Two,
            &[RoleClass::Callable],
            &INLINE_CALLABLE_ALIASES,
        ),
        entry(
            EXTRACT_AND_MOVE_CALLABLE,
            Tier::Two,
            &[RoleClass::Callable],
            &EXTRACT_AND_MOVE_CALLABLE_ALIASES,
        ),
        entry(
            MOVE_AND_INLINE_CALLABLE,
            Tier::Two,
            &[RoleClass::Callable],
            &MOVE_AND_INLINE_CALLABLE_ALIASES,
        ),
        entry(
            EXTRACT_TYPE,
            Tier::Two,
            &[RoleClass::Type],
            &EXTRACT_TYPE_ALIASES,
        ),
        entry(
            INLINE_TYPE,
            Tier::Two,
            &[RoleClass::Type],
            &INLINE_TYPE_ALIASES,
        ),
        entry(
            CHANGE_DECLARED_TYPE,
            Tier::One,
            &[RoleClass::Variable, RoleClass::Callable],
            &CHANGE_DECLARED_TYPE_ALIASES,
        ),
        entry(
            CHANGE_MODIFIER,
            Tier::One,
            &[RoleClass::Type, RoleClass::Callable, RoleClass::Variable],
            &CHANGE_MODIFIER_ALIASES,
        ),
        entry(
            CHANGE_ANNOTATION,
            Tier::One,
            &[RoleClass::Type, RoleClass::Callable, RoleClass::Variable],
            &CHANGE_ANNOTATION_ALIASES,
        ),
        entry(
            CHANGE_SUPERTYPE,
            Tier::One,
            &[RoleClass::Type],
            &CHANGE_SUPERTYPE_ALIASES,
        ),
        entry(
            ENCAPSULATE_FIELD,
            Tier::Two,
            &[RoleClass::Variable],
            &ENCAPSULATE_FIELD_ALIASES,
        ),
        entry(
            INTRODUCE_PARAMETER_OBJECT,
            Tier::Two,
            &[RoleClass::Callable],
            &INTRODUCE_PARAMETER_OBJECT_ALIASES,
        ),
    ]
}

/// The names `catalogue` gives `id`, restricted to those that apply to
/// `class` (aliases without a role class always apply).
pub fn aliases_for(id: OperatorId, class: Option<RoleClass>) -> Vec<Alias> {
    catalogue()
        .into_iter()
        .find(|e| e.id == id)
        .map(|e| {
            e.aliases
                .iter()
                .copied()
                .filter(|a| a.when.is_none() || class.is_none() || a.when == class)
                .collect()
        })
        .unwrap_or_default()
}
