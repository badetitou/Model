//! The built-in operators. Adding one is adding a file under `builtin/` and
//! one `operator!` line here.

use std::collections::BTreeSet;

use super::operator::Operator;
use super::types::OperatorId;

macro_rules! operators {
    ($( $path:literal => $module:ident :: $ty:ident ),* $(,)?) => {
        $( #[path = $path] mod $module; )*

        /// Every built-in operator, in a fixed order.
        pub fn builtin() -> Vec<Box<dyn Operator>> {
            vec![ $( Box::new($module::$ty) ),* ]
        }
    };
}

operators! {
    "builtin/move_file.rs" => move_file::MoveFile,
    "builtin/move_namespace.rs" => move_namespace::MoveNamespace,
    "builtin/rename.rs" => rename::Rename,
    "builtin/move_type.rs" => move_type::MoveType,
    "builtin/move_and_rename.rs" => move_and_rename::MoveAndRename,
    "builtin/rename_member.rs" => rename_member::RenameMember,
    "builtin/move_member.rs" => move_member::MoveMember,
    "builtin/move_and_rename_member.rs" => move_and_rename_member::MoveAndRenameMember,
    "builtin/pull_up_member.rs" => pull_up_member::PullUpMember,
    "builtin/push_down_member.rs" => push_down_member::PushDownMember,
    "builtin/extract_supertype.rs" => extract_supertype::ExtractSupertype,
    "builtin/collapse_hierarchy.rs" => collapse_hierarchy::CollapseHierarchy,
    "builtin/change_supertype.rs" => change_supertype::ChangeSupertype,
    "builtin/change_annotation.rs" => change_annotation::ChangeAnnotation,
    "builtin/change_modifier.rs" => change_modifier::ChangeModifier,
    "builtin/change_declared_type.rs" => change_declared_type::ChangeDeclaredType,
    "builtin/change_signature.rs" => change_signature::ChangeSignature,
    "builtin/rename_parameter.rs" => rename_parameter::RenameParameter,
    "builtin/extract_callable.rs" => extract_callable::ExtractCallable,
    "builtin/inline_callable.rs" => inline_callable::InlineCallable,
    "builtin/extract_and_move_callable.rs" => extract_and_move_callable::ExtractAndMoveCallable,
    "builtin/move_and_inline_callable.rs" => move_and_inline_callable::MoveAndInlineCallable,
    "builtin/extract_type.rs" => extract_type::ExtractType,
    "builtin/inline_type.rs" => inline_type::InlineType,
    "builtin/encapsulate_field.rs" => encapsulate_field::EncapsulateField,
    "builtin/introduce_parameter_object.rs" => introduce_parameter_object::IntroduceParameterObject,
}

/// Ids of the built-in operators.
pub fn builtin_ids() -> BTreeSet<OperatorId> {
    builtin().iter().map(|o| o.id()).collect()
}
