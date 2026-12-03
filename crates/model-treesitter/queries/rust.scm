; Model extraction query for Rust (tree-sitter-rust 0.24).
; Captures: see crates/model-treesitter/README.md.
;
; An `impl` block is a `rust.impl` container named after its type (keyed
; `Type:`, `Type+1:`...), so it never collides with the type's own entity;
; its functions become methods. `impl Trait for Type` makes the block
; implement `Trait`; the functions it holds override the trait's by name.

; ---- definitions -----------------------------------------------------------

; `mod a { ... }` only: `mod a;` is the file `a.rs`, already a namespace.
(mod_item name: (identifier) @name body: (declaration_list)) @definition.module

(struct_item name: (type_identifier) @name) @definition.struct
(union_item name: (type_identifier) @name) @definition.union
(enum_item name: (type_identifier) @name) @definition.enum
(enum_variant name: (identifier) @name) @definition.rust.enum_variant
(trait_item name: (type_identifier) @name) @definition.trait
(type_item name: (type_identifier) @name) @definition.type_alias
(function_item name: (identifier) @name) @definition.function
(function_signature_item name: (identifier) @name) @definition.method
(const_item name: (identifier) @name) @definition.constant
(static_item name: (identifier) @name) @definition.constant
(macro_definition name: (identifier) @name) @definition.macro
(field_declaration name: (field_identifier) @name) @definition.field

(impl_item type: (type_identifier) @name) @definition.rust.impl
(impl_item type: (scoped_type_identifier name: (type_identifier) @name)) @definition.rust.impl
(impl_item type: (generic_type type: (type_identifier) @name)) @definition.rust.impl
(impl_item type: (generic_type type: (scoped_type_identifier name: (type_identifier) @name))) @definition.rust.impl
(impl_item type: (reference_type type: (type_identifier) @name)) @definition.rust.impl

; ---- relations -------------------------------------------------------------

; `impl Trait for Type`: the block implements the trait.
(impl_item trait: (type_identifier) @name) @relation.implements
(impl_item trait: (scoped_type_identifier name: (type_identifier) @name)) @relation.implements
(impl_item trait: (generic_type type: (type_identifier) @name)) @relation.implements
(impl_item trait: (generic_type type: (scoped_type_identifier name: (type_identifier) @name))) @relation.implements

; `trait A: B + C`
(trait_item bounds: (trait_bounds (type_identifier) @name)) @relation.inherits
(trait_item bounds: (trait_bounds (scoped_type_identifier name: (type_identifier) @name))) @relation.inherits
(trait_item bounds: (trait_bounds (generic_type type: (type_identifier) @name))) @relation.inherits

; `use a::B;`, `use a::{B, c::D};`, `use a::B as E;`: the imported types
; (capitalised; lower-case names are modules and functions).
((use_declaration argument: (scoped_identifier name: (identifier) @name)) @relation.imports
  (#match? @name "^[A-Z]"))
((use_declaration argument: (scoped_use_list list: (use_list (identifier) @name))) @relation.imports
  (#match? @name "^[A-Z]"))
((use_declaration argument: (scoped_use_list list: (use_list (scoped_identifier name: (identifier) @name)))) @relation.imports
  (#match? @name "^[A-Z]"))
((use_declaration argument: (scoped_use_list list: (use_list (use_as_clause path: [
  (identifier) @name
  (scoped_identifier name: (identifier) @name)
])))) @relation.imports
  (#match? @name "^[A-Z]"))
((use_declaration argument: (use_as_clause path: (scoped_identifier name: (identifier) @name))) @relation.imports
  (#match? @name "^[A-Z]"))
((use_declaration argument: (use_list (identifier) @name)) @relation.imports
  (#match? @name "^[A-Z]"))

(use_declaration) @prop.imports

; Calls by name: `f()`, `a.f()`, `T::f()`, `f::<X>()`, `a.f::<X>()`.
(call_expression function: [
  (identifier) @name
  (field_expression field: (field_identifier) @name)
  (scoped_identifier name: (identifier) @name)
  (generic_function function: [
    (identifier) @name
    (field_expression field: (field_identifier) @name)
    (scoped_identifier name: (identifier) @name)
  ])
]) @reference.call

; Uses of a type: `Type { .. }` and the `Type::` of an associated item.
(struct_expression name: (type_identifier) @name) @reference.type
((scoped_identifier path: (identifier) @name) @reference.type
  (#match? @name "^[A-Z]"))
(field_declaration name: (field_identifier) @typed type: (type_identifier) @name) @reference.declared_type
(field_declaration name: (field_identifier) @typed type: (generic_type type: (type_identifier) @name)) @reference.declared_type

; ---- complexity ------------------------------------------------------------

; One decision point per branch: `if`, each `match` arm, loops, `?`, `&&`, `||`.
[
  (if_expression)
  (match_arm)
  (for_expression)
  (while_expression)
  (loop_expression)
  (try_expression)
] @complexity.branch

(binary_expression operator: ["&&" "||"]) @complexity.branch
