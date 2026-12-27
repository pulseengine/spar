//! Lowering from CST to ItemTree.
//!
//! Walks the syntax tree produced by spar-syntax and extracts
//! a condensed item tree with only the declaration shapes.

use spar_syntax::ast::{self, AstNode};
use spar_syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

use spar_annex::emv2::Emv2Model;

use crate::item_tree::*;
use crate::name::{ClassifierRef, Name, PropertyRef};

/// Lift EMV2 annex subclauses that are direct children of a component
/// type/impl node into the item tree, returning their arena indices.
///
/// Non-EMV2 annex languages remain dropped (only their diagnostics apply
/// elsewhere). REQ-EMV2-PROPAGATION-002, layer 2, GitHub #294.
fn lower_emv2_subclauses(node: &SyntaxNode, tree: &mut ItemTree) -> Vec<Emv2SubclauseIdx> {
    let mut out = Vec::new();
    for sub in node
        .children()
        .filter(|c| c.kind() == SyntaxKind::ANNEX_SUBCLAUSE)
    {
        let Some((name, text)) = spar_annex::extract_annex_content(&sub) else {
            continue;
        };
        // Other annex languages stay dropped.
        if !name.eq_ignore_ascii_case("EMV2") {
            continue;
        }
        let parsed = spar_annex::emv2::parse(&text);
        let model = Emv2Model::from_syntax(&parsed.syntax_node());
        let idx = tree.emv2_subclauses.alloc(Emv2Subclause {
            name: Name::new(&name),
            model,
        });
        out.push(idx);
    }
    out
}

/// Lower a parsed source file into an item tree.
pub fn lower_file(root: &SyntaxNode) -> ItemTree {
    let mut tree = ItemTree::default();
    let mut diagnostics = Vec::new();
    let file = match ast::SourceFile::cast(root.clone()) {
        Some(f) => f,
        None => return tree,
    };

    for pkg in file.packages() {
        lower_package(&pkg, &mut tree, &mut diagnostics);
    }

    for ps in file.property_sets() {
        lower_property_set(&ps, &mut tree);
    }

    tree.diagnostics = diagnostics;
    tree
}

fn lower_package(
    pkg: &ast::AadlPackage,
    tree: &mut ItemTree,
    diagnostics: &mut Vec<LoweringDiagnostic>,
) {
    // Package name is inside a NAME node child
    let name = match package_name(pkg.syntax()) {
        Some(n) => n,
        None => return,
    };

    let mut with_clauses = Vec::new();
    let mut public_items = Vec::new();
    let mut private_items = Vec::new();
    let mut renames = Vec::new();

    // Walk children to find sections and with clauses
    for child in pkg.syntax().children() {
        match child.kind() {
            SyntaxKind::WITH_CLAUSE => {
                collect_with_names(&child, &mut with_clauses);
            }
            SyntaxKind::PUBLIC_SECTION => {
                lower_section_with_visibility(
                    &child,
                    tree,
                    &mut public_items,
                    &mut with_clauses,
                    &mut renames,
                    true,
                    diagnostics,
                );
            }
            SyntaxKind::PRIVATE_SECTION => {
                lower_section_with_visibility(
                    &child,
                    tree,
                    &mut private_items,
                    &mut with_clauses,
                    &mut renames,
                    false,
                    diagnostics,
                );
            }
            _ => {}
        }
    }

    tree.packages.alloc(Package {
        name,
        with_clauses,
        public_items,
        private_items,
        renames,
    });
}

fn collect_with_names(with_node: &SyntaxNode, names: &mut Vec<Name>) {
    // Collect all NAME nodes in the with clause.
    // NAME nodes contain the IDENT (possibly dotted for qualified names).
    // We use the full text (trimmed) so dotted names like "Pkg.Sub" are preserved.
    for child in with_node.children() {
        if child.kind() == SyntaxKind::NAME {
            // For simple names: NAME → IDENT "DataTypes"
            // For dotted names: NAME → IDENT.IDENT "Pkg.Sub"
            names.push(Name::new(&path_text(&child)));
        }
    }
}

fn lower_section_with_visibility(
    section: &SyntaxNode,
    tree: &mut ItemTree,
    items: &mut Vec<ItemRef>,
    with_clauses: &mut Vec<Name>,
    renames_out: &mut Vec<RenamesIdx>,
    is_public: bool,
    diagnostics: &mut Vec<LoweringDiagnostic>,
) {
    for child in section.children() {
        match child.kind() {
            SyntaxKind::WITH_CLAUSE => {
                collect_with_names(&child, with_clauses);
            }
            SyntaxKind::COMPONENT_TYPE => {
                if let Some(item_ref) =
                    lower_component_type_with_visibility(&child, tree, is_public)
                {
                    items.push(item_ref);
                }
            }
            SyntaxKind::COMPONENT_IMPL => {
                if let Some(item_ref) =
                    lower_component_impl_with_visibility(&child, tree, is_public)
                {
                    items.push(item_ref);
                }
            }
            SyntaxKind::FEATURE_GROUP_TYPE => {
                if let Some(item_ref) =
                    lower_feature_group_type_with_visibility(&child, tree, is_public)
                {
                    items.push(item_ref);
                }
            }
            SyntaxKind::PROPERTY_SET => {
                if let Some(item_ref) = lower_property_set_in_section(&child, tree) {
                    items.push(item_ref);
                }
            }
            SyntaxKind::ANNEX_LIBRARY => {
                items.push(ItemRef::AnnexLibrary);
                // STPA-REQ-002: warn that annex content was not processed
                diagnostics.push(LoweringDiagnostic {
                    message: "annex library content not processed (no registered annex parser)"
                        .to_string(),
                    severity: LoweringSeverity::Warning,
                });
            }
            SyntaxKind::RENAMES_CLAUSE => {
                if let Some(idx) = lower_renames_clause(&child, tree) {
                    renames_out.push(idx);
                }
            }
            // STPA-REQ-004: Non-semantic kinds intentionally ignored
            SyntaxKind::ERROR
            | SyntaxKind::WHITESPACE
            | SyntaxKind::COMMENT
            | SyntaxKind::NAME
            | SyntaxKind::END_KW
            | SyntaxKind::SEMICOLON
            | SyntaxKind::PACKAGE_PROPERTIES
            | SyntaxKind::ANNEX_SUBCLAUSE => {}
            // STPA-REQ-004: Warn on any unhandled semantic construct
            other => {
                diagnostics.push(LoweringDiagnostic {
                    message: format!("unhandled syntax construct in package section: {:?}", other),
                    severity: LoweringSeverity::Warning,
                });
            }
        }
    }
}

fn lower_component_type_with_visibility(
    node: &SyntaxNode,
    tree: &mut ItemTree,
    is_public: bool,
) -> Option<ItemRef> {
    let category = extract_category(node)?;
    let name = extract_decl_name(node)?;

    let extends = node
        .children()
        .find(|c| c.kind() == SyntaxKind::TYPE_EXTENSION)
        .and_then(|ext| extract_classifier_ref_from_child(&ext));

    let mut features = Vec::new();
    if let Some(feat_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::FEATURE_SECTION)
    {
        lower_features(&feat_section, tree, &mut features);
    }

    let mut flow_specs = Vec::new();
    if let Some(flow_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::FLOW_SPEC_SECTION)
    {
        lower_flow_specs(&flow_section, tree, &mut flow_specs);
    }

    let mut modes = Vec::new();
    let mut mode_transitions = Vec::new();
    if let Some(mode_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::MODE_SECTION)
    {
        lower_modes(&mode_section, tree, &mut modes, &mut mode_transitions);
    }

    let mut prototypes = Vec::new();
    if let Some(proto_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROTOTYPE_SECTION)
    {
        lower_prototypes(&proto_section, tree, &mut prototypes);
    }

    let mut property_associations = Vec::new();
    if let Some(prop_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
    {
        lower_property_associations(&prop_section, tree, &mut property_associations);
    }

    let requires_modes = node
        .children()
        .find(|c| c.kind() == SyntaxKind::MODE_SECTION)
        .is_some_and(|ms| has_requires_modes_prefix(&ms));

    let emv2 = lower_emv2_subclauses(node, tree);

    let idx = tree.component_types.alloc(ComponentTypeItem {
        name,
        category,
        is_public,
        extends,
        features,
        flow_specs,
        modes,
        mode_transitions,
        prototypes,
        property_associations,
        requires_modes,
        emv2,
    });
    Some(ItemRef::ComponentType(idx))
}

fn lower_component_impl_with_visibility(
    node: &SyntaxNode,
    tree: &mut ItemTree,
    is_public: bool,
) -> Option<ItemRef> {
    let category = extract_category(node)?;

    // Extract type_name from REALIZATION child
    let realization = node
        .children()
        .find(|c| c.kind() == SyntaxKind::REALIZATION)?;
    let type_name = Name::new(&realization.text().to_string());

    // Extract impl_name: the IDENT token after the DOT
    let impl_name = extract_impl_name(node)?;

    let extends = node
        .children()
        .find(|c| c.kind() == SyntaxKind::IMPL_EXTENSION)
        .and_then(|ext| extract_classifier_ref_from_child(&ext));

    let mut prototypes = Vec::new();
    if let Some(proto_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROTOTYPE_SECTION)
    {
        lower_prototypes(&proto_section, tree, &mut prototypes);
    }

    let mut subcomponents = Vec::new();
    if let Some(sub_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::SUBCOMPONENT_SECTION)
    {
        lower_subcomponents(&sub_section, tree, &mut subcomponents);
    }

    let mut connections = Vec::new();
    if let Some(conn_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::CONNECTION_SECTION)
    {
        lower_connections(&conn_section, tree, &mut connections);
    }

    let mut end_to_end_flows = Vec::new();
    let mut flow_impls = Vec::new();
    if let Some(flow_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::FLOW_IMPL_SECTION)
    {
        lower_flow_impl_section(&flow_section, tree, &mut end_to_end_flows, &mut flow_impls);
    }

    let mut call_sequences = Vec::new();
    if let Some(call_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::CALL_SECTION)
    {
        lower_call_sequences(&call_section, tree, &mut call_sequences);
    }

    let mut modes = Vec::new();
    let mut mode_transitions = Vec::new();
    if let Some(mode_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::MODE_SECTION)
    {
        lower_modes(&mode_section, tree, &mut modes, &mut mode_transitions);
    }

    let mut property_associations = Vec::new();
    if let Some(prop_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
    {
        lower_property_associations(&prop_section, tree, &mut property_associations);
    }

    let requires_modes = node
        .children()
        .find(|c| c.kind() == SyntaxKind::MODE_SECTION)
        .is_some_and(|ms| has_requires_modes_prefix(&ms));

    let emv2 = lower_emv2_subclauses(node, tree);

    let idx = tree.component_impls.alloc(ComponentImplItem {
        type_name,
        impl_name,
        category,
        is_public,
        extends,
        subcomponents,
        connections,
        end_to_end_flows,
        flow_impls,
        modes,
        mode_transitions,
        prototypes,
        call_sequences,
        property_associations,
        requires_modes,
        emv2,
    });
    // `internal features` / `processor features`: names only (#555).
    for section in node.children().filter(|c| {
        matches!(
            c.kind(),
            SyntaxKind::INTERNAL_FEATURES_SECTION | SyntaxKind::PROCESSOR_FEATURES_SECTION
        )
    }) {
        for feat in section.children() {
            if let Some(tok) = first_ident_token(&feat) {
                tree.impl_local_features.push((idx, Name::new(tok.text())));
            }
        }
    }
    Some(ItemRef::ComponentImpl(idx))
}

/// Check whether a MODE_SECTION CST node starts with a `REQUIRES_KW` token,
/// indicating `requires modes` (derived mode behaviour) rather than own mode
/// declarations.
fn has_requires_modes_prefix(mode_section: &SyntaxNode) -> bool {
    mode_section
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .any(|tok| tok.kind() == SyntaxKind::REQUIRES_KW)
}

fn lower_feature_group_type_with_visibility(
    node: &SyntaxNode,
    tree: &mut ItemTree,
    is_public: bool,
) -> Option<ItemRef> {
    let name = extract_decl_name(node)?;

    let extends = node
        .children()
        .find(|c| c.kind() == SyntaxKind::TYPE_EXTENSION)
        .and_then(|ext| extract_classifier_ref_from_child(&ext));

    // Look for `inverse of ClassifierRef`
    let inverse_of = extract_inverse_of(node);

    let mut features = Vec::new();
    if let Some(feat_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::FEATURE_SECTION)
    {
        lower_features(&feat_section, tree, &mut features);
    }

    let mut prototypes = Vec::new();
    if let Some(proto_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROTOTYPE_SECTION)
    {
        lower_prototypes(&proto_section, tree, &mut prototypes);
    }

    let idx = tree.feature_group_types.alloc(FeatureGroupTypeItem {
        name,
        is_public,
        extends,
        inverse_of,
        features,
        prototypes,
    });
    Some(ItemRef::FeatureGroupType(idx))
}

// ── Renames lowering ────────────────────────────────────────────────

fn lower_renames_clause(node: &SyntaxNode, tree: &mut ItemTree) -> Option<RenamesIdx> {
    // A RENAMES_CLAUSE can be:
    //   Named:   IDENT RENAMES_KW [PACKAGE_KW NAME | category CLASSIFIER_REF | FEATURE_KW GROUP_KW CLASSIFIER_REF]
    //   Unnamed: RENAMES_KW [PACKAGE_KW NAME | category CLASSIFIER_REF | ...]
    //
    // We look for an alias (first IDENT before RENAMES_KW) and the target name.

    let mut alias: Option<String> = None;
    let mut kind = RenamesKind::Classifier;
    let mut has_package_kw = false;
    let mut has_feature_group = false;
    let mut past_renames = false;

    // Determine if this is a named renames (first token is IDENT before RENAMES_KW)
    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::IDENT if !past_renames && alias.is_none() => {
                    alias = Some(tok.text().to_string());
                }
                SyntaxKind::RENAMES_KW => {
                    past_renames = true;
                }
                SyntaxKind::PACKAGE_KW if past_renames => {
                    has_package_kw = true;
                    kind = RenamesKind::Package;
                }
                SyntaxKind::FEATURE_KW if past_renames => {
                    has_feature_group = true;
                }
                SyntaxKind::GROUP_KW if past_renames && has_feature_group => {
                    kind = RenamesKind::FeatureGroup;
                }
                _ => {}
            }
        }
    }

    // We need an alias name for named renames; skip unnamed renames for now
    let alias_name = alias?;

    // Extract the target name from NAME or CLASSIFIER_REF children after renames kw
    let original_name = if has_package_kw {
        // `alias renames package PkgName;` — look for NAME child
        node.children()
            .find(|c| c.kind() == SyntaxKind::NAME)
            .map(|n| path_text(&n))
    } else {
        // `alias renames <category> Pkg::Classifier;` or
        // `alias renames feature group Pkg::FGT;`
        // Look for CLASSIFIER_REF child or collect remaining idents
        node.children()
            .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
            .map(|cr| path_text(&cr))
            .or_else(|| {
                // Fallback: collect text after the keyword(s) before semicolon
                let mut collecting = false;
                let mut parts = Vec::new();
                for elem in node.children_with_tokens() {
                    if let Some(tok) = elem.as_token() {
                        if tok.kind() == SyntaxKind::RENAMES_KW {
                            collecting = true;
                            continue;
                        }
                        if tok.kind() == SyntaxKind::SEMICOLON {
                            break;
                        }
                        if collecting && tok.kind() == SyntaxKind::IDENT {
                            parts.push(tok.text().to_string());
                        }
                    }
                }
                if parts.len() > 1 {
                    // Skip alias and category tokens, take the last part as target
                    parts.last().cloned()
                } else {
                    None
                }
            })
    };

    let original = original_name?;
    if original.is_empty() {
        return None;
    }

    Some(tree.renames.alloc(RenamesItem {
        alias: Name::new(&alias_name),
        original: Name::new(&original),
        kind,
    }))
}

fn lower_property_set(ps: &ast::PropertySet, tree: &mut ItemTree) {
    let name = match extract_name_text(ps.syntax()) {
        Some(n) => n,
        None => return,
    };

    let (property_defs, property_type_defs, property_constants) =
        extract_property_set_items(ps.syntax());

    tree.property_sets.alloc(PropertySetItem {
        name,
        property_defs,
        property_type_defs,
        property_constants,
    });
}

fn lower_property_set_in_section(node: &SyntaxNode, tree: &mut ItemTree) -> Option<ItemRef> {
    let name = extract_name_text(node)?;

    let (property_defs, property_type_defs, property_constants) = extract_property_set_items(node);

    let idx = tree.property_sets.alloc(PropertySetItem {
        name,
        property_defs,
        property_type_defs,
        property_constants,
    });
    Some(ItemRef::PropertySet(idx))
}

fn extract_property_set_items(
    node: &SyntaxNode,
) -> (
    Vec<PropertyDefItem>,
    Vec<PropertyTypeDefItem>,
    Vec<PropertyConstantItem>,
) {
    let mut defs = Vec::new();
    let mut type_defs = Vec::new();
    let mut constants = Vec::new();

    for child in node.children() {
        match child.kind() {
            SyntaxKind::PROPERTY_DEFINITION => {
                if let Some(tok) = first_ident_token(&child) {
                    let type_def = child
                        .children()
                        .find(|c| c.kind() == SyntaxKind::PROPERTY_TYPE)
                        .and_then(|pt| lower_property_type_def(&pt));

                    let default_value = extract_property_def_default(&child);
                    let applies_to = extract_applies_to_list(&child);

                    defs.push(PropertyDefItem {
                        name: Name::new(tok.text()),
                        type_def,
                        default_value,
                        applies_to,
                    });
                }
            }
            SyntaxKind::PROPERTY_TYPE_DECL => {
                if let Some(tok) = first_ident_token(&child) {
                    let type_def = child
                        .children()
                        .find(|c| c.kind() == SyntaxKind::PROPERTY_TYPE)
                        .and_then(|pt| lower_property_type_def(&pt));

                    type_defs.push(PropertyTypeDefItem {
                        name: Name::new(tok.text()),
                        type_def,
                    });
                }
            }
            SyntaxKind::PROPERTY_CONSTANT => {
                if let Some(tok) = first_ident_token(&child) {
                    let type_def = child
                        .children()
                        .find(|c| c.kind() == SyntaxKind::PROPERTY_TYPE)
                        .and_then(|pt| lower_property_type_def(&pt));

                    // The constant value is after the FAT_ARROW
                    let value =
                        find_property_value_node(&child).and_then(|vn| lower_property_expr(&vn));

                    constants.push(PropertyConstantItem {
                        name: Name::new(tok.text()),
                        type_def,
                        value,
                    });
                }
            }
            _ => {}
        }
    }

    (defs, type_defs, constants)
}

// ── Property type definition lowering ──────────────────────────────

/// Lower a PROPERTY_TYPE CST node into a `PropertyTypeDef`.
///
/// The PROPERTY_TYPE node wraps the type keywords and their arguments
/// as produced by the parser's `property_type` rule.
fn lower_property_type_def(node: &SyntaxNode) -> Option<PropertyTypeDef> {
    // Collect tokens and children from the PROPERTY_TYPE node
    let mut tokens: Vec<(SyntaxKind, String)> = Vec::new();
    let mut child_nodes: Vec<SyntaxNode> = Vec::new();

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token()
            && !tok.kind().is_trivia()
        {
            tokens.push((tok.kind(), tok.text().to_string()));
        }
        if let Some(n) = elem.as_node() {
            child_nodes.push(n.clone());
        }
    }

    // Find the primary type keyword
    let first_kw = tokens.iter().find(|(k, _)| {
        matches!(
            k,
            SyntaxKind::AADLINTEGER_KW
                | SyntaxKind::AADLREAL_KW
                | SyntaxKind::AADLSTRING_KW
                | SyntaxKind::AADLBOOLEAN_KW
                | SyntaxKind::ENUMERATION_KW
                | SyntaxKind::LIST_KW
                | SyntaxKind::RANGE_KW
                | SyntaxKind::RECORD_KW
                | SyntaxKind::UNITS_KW
                | SyntaxKind::CLASSIFIER_KW
                | SyntaxKind::REFERENCE_KW
        )
    });

    match first_kw.map(|(k, _)| *k) {
        Some(SyntaxKind::AADLINTEGER_KW) => {
            let units = extract_units_ref(&tokens, &child_nodes);
            Some(PropertyTypeDef::AadlInteger { range: None, units })
        }
        Some(SyntaxKind::AADLREAL_KW) => {
            let units = extract_units_ref(&tokens, &child_nodes);
            Some(PropertyTypeDef::AadlReal { range: None, units })
        }
        Some(SyntaxKind::AADLSTRING_KW) => Some(PropertyTypeDef::AadlString),
        Some(SyntaxKind::AADLBOOLEAN_KW) => Some(PropertyTypeDef::AadlBoolean),
        Some(SyntaxKind::ENUMERATION_KW) => {
            let mut variants = Vec::new();
            let mut in_parens = false;
            for (kind, text) in &tokens {
                match kind {
                    SyntaxKind::L_PAREN => in_parens = true,
                    SyntaxKind::R_PAREN => break,
                    SyntaxKind::IDENT if in_parens => {
                        variants.push(Name::new(text));
                    }
                    _ => {}
                }
            }
            Some(PropertyTypeDef::Enumeration(variants))
        }
        Some(SyntaxKind::LIST_KW) => {
            // list of <type> -- inner type is a nested PROPERTY_TYPE child
            let inner = child_nodes
                .iter()
                .find(|c| c.kind() == SyntaxKind::PROPERTY_TYPE)
                .and_then(lower_property_type_def)
                .unwrap_or(PropertyTypeDef::AadlString);
            Some(PropertyTypeDef::ListOf(Box::new(inner)))
        }
        Some(SyntaxKind::RANGE_KW) => {
            // range of <type> -- inner type is a nested PROPERTY_TYPE child
            let inner = child_nodes
                .iter()
                .find(|c| c.kind() == SyntaxKind::PROPERTY_TYPE)
                .and_then(lower_property_type_def)
                .unwrap_or(PropertyTypeDef::AadlInteger {
                    range: None,
                    units: None,
                });
            Some(PropertyTypeDef::Range(Box::new(inner)))
        }
        Some(SyntaxKind::RECORD_KW) => {
            let mut fields = Vec::new();
            for child in &child_nodes {
                if child.kind() == SyntaxKind::RECORD_FIELD {
                    let field_name = first_ident_token(child).map(|t| Name::new(t.text()));
                    let field_type = child
                        .children()
                        .find(|c| c.kind() == SyntaxKind::PROPERTY_TYPE)
                        .and_then(|pt| lower_property_type_def(&pt))
                        .unwrap_or(PropertyTypeDef::AadlString);
                    if let Some(name) = field_name {
                        fields.push((name, field_type));
                    }
                }
            }
            Some(PropertyTypeDef::RecordType(fields))
        }
        Some(SyntaxKind::UNITS_KW) => {
            let mut units = Vec::new();
            let mut in_parens = false;
            let mut idx = 0;
            while idx < tokens.len() {
                let (kind, text) = &tokens[idx];
                match kind {
                    SyntaxKind::L_PAREN => in_parens = true,
                    SyntaxKind::R_PAREN => break,
                    SyntaxKind::IDENT if in_parens => {
                        let unit_name = Name::new(text);
                        // Check for `=> base * factor`
                        if idx + 1 < tokens.len() && tokens[idx + 1].0 == SyntaxKind::FAT_ARROW {
                            // Skip =>
                            idx += 2;
                            // base unit name
                            let base_name =
                                if idx < tokens.len() && tokens[idx].0 == SyntaxKind::IDENT {
                                    let b = Name::new(&tokens[idx].1);
                                    idx += 1;
                                    b
                                } else {
                                    Name::new("?")
                                };
                            // * factor
                            if idx < tokens.len() && tokens[idx].0 == SyntaxKind::STAR {
                                idx += 1;
                                let factor = if idx < tokens.len()
                                    && (tokens[idx].0 == SyntaxKind::INTEGER_LIT
                                        || tokens[idx].0 == SyntaxKind::REAL_LIT)
                                {
                                    let f = parse_aadl_integer_or_real(&tokens[idx].1);
                                    idx += 1;
                                    f
                                } else {
                                    1
                                };
                                units.push((unit_name, Some((base_name, factor))));
                            } else {
                                units.push((unit_name, Some((base_name, 1))));
                            }
                            continue; // skip normal idx increment
                        } else {
                            // Base unit (no conversion factor)
                            units.push((unit_name, None));
                        }
                    }
                    _ => {}
                }
                idx += 1;
            }
            Some(PropertyTypeDef::UnitsType(units))
        }
        Some(SyntaxKind::CLASSIFIER_KW) => {
            // classifier [(category)]
            let category = child_nodes
                .iter()
                .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
                .and_then(|cr| {
                    let text = cr.text().to_string().trim().to_string();
                    parse_category(&text)
                });
            Some(PropertyTypeDef::Classifier(category))
        }
        Some(SyntaxKind::REFERENCE_KW) => {
            // reference [(category)]
            let category = child_nodes
                .iter()
                .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
                .and_then(|cr| {
                    let text = cr.text().to_string().trim().to_string();
                    parse_category(&text)
                });
            Some(PropertyTypeDef::Reference(category))
        }
        None => {
            // No type keyword -- could be a type reference (IDENT)
            // The parser wraps `IDENT` in a CLASSIFIER_REF child
            if let Some(cr) = child_nodes
                .iter()
                .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
            {
                let text = cr.text().to_string().trim().to_string();
                if !text.is_empty() {
                    return Some(PropertyTypeDef::TypeRef(Name::new(&text)));
                }
            }
            // Fallback: use the text of any IDENT token
            for (kind, text) in &tokens {
                if *kind == SyntaxKind::IDENT {
                    return Some(PropertyTypeDef::TypeRef(Name::new(text)));
                }
            }
            None
        }
        _ => None,
    }
}

/// Extract `units UnitTypeName` reference from token list.
///
/// Looks for UNITS_KW followed by a CLASSIFIER_REF child node or IDENT token.
fn extract_units_ref(tokens: &[(SyntaxKind, String)], children: &[SyntaxNode]) -> Option<Name> {
    let has_units_kw = tokens.iter().any(|(k, _)| *k == SyntaxKind::UNITS_KW);
    if !has_units_kw {
        return None;
    }
    // First try CLASSIFIER_REF child
    if let Some(cr) = children
        .iter()
        .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
    {
        let text = cr.text().to_string().trim().to_string();
        if !text.is_empty() {
            return Some(Name::new(&text));
        }
    }
    // Fallback: IDENT token after UNITS_KW
    let mut saw_units = false;
    for (kind, text) in tokens {
        if *kind == SyntaxKind::UNITS_KW {
            saw_units = true;
            continue;
        }
        if saw_units && *kind == SyntaxKind::IDENT {
            return Some(Name::new(text));
        }
    }
    None
}

/// Extract the default value expression from a PROPERTY_DEFINITION node.
///
/// The default value appears after FAT_ARROW but before APPLIES_KW.
fn extract_property_def_default(node: &SyntaxNode) -> Option<PropertyExpr> {
    let mut past_type = false;
    let mut past_arrow = false;

    for elem in node.children_with_tokens() {
        if let Some(n) = elem.as_node() {
            if n.kind() == SyntaxKind::PROPERTY_TYPE {
                past_type = true;
                continue;
            }
            if past_arrow {
                // Try to lower this node as a property expression
                if let Some(expr) = lower_property_expr(n) {
                    return Some(expr);
                }
            }
        }
        if let Some(tok) = elem.as_token() {
            if tok.kind() == SyntaxKind::FAT_ARROW && past_type {
                past_arrow = true;
                continue;
            }
            if tok.kind() == SyntaxKind::APPLIES_KW {
                break;
            }
        }
    }
    None
}

/// Extract the `applies to (cat1, cat2, ...)` list from a PROPERTY_DEFINITION node.
///
/// Returns a list of `AppliesToKind` values.
fn extract_applies_to_list(node: &SyntaxNode) -> Vec<AppliesToKind> {
    let mut result = Vec::new();
    let mut past_applies_to = false;
    let mut in_parens = false;

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::APPLIES_KW => past_applies_to = true,
                SyntaxKind::TO_KW if past_applies_to => {}
                SyntaxKind::L_PAREN if past_applies_to => in_parens = true,
                SyntaxKind::R_PAREN if in_parens => break,
                SyntaxKind::ALL_KW if in_parens => {
                    result.push(AppliesToKind::All);
                }
                SyntaxKind::IDENT if in_parens => {
                    let text = tok.text();
                    result.push(parse_applies_to_name(text));
                }
                _ => {}
            }
        }
        if let Some(n) = elem.as_node()
            && in_parens
            && n.kind() == SyntaxKind::COMPONENT_CATEGORY
        {
            let text = n.text().to_string();
            let normalized: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some(cat) = parse_category(&normalized) {
                result.push(AppliesToKind::Category(cat));
            } else {
                result.push(AppliesToKind::Named(Name::new(&normalized)));
            }
        }
    }

    result
}

/// Parse a single `applies to` entry from its text form.
fn parse_applies_to_name(text: &str) -> AppliesToKind {
    match text.to_lowercase().as_str() {
        "all" => AppliesToKind::All,
        "connection" | "connections" => AppliesToKind::Connection,
        "flow" | "flows" => AppliesToKind::Flow,
        "mode" | "modes" => AppliesToKind::Mode,
        "port" | "ports" => AppliesToKind::Port,
        "access" => AppliesToKind::Access,
        _ => AppliesToKind::Named(Name::new(text)),
    }
}

// ── Feature lowering ───────────────────────────────────────────────

fn lower_features(section: &SyntaxNode, tree: &mut ItemTree, out: &mut Vec<FeatureIdx>) {
    for child in section.children() {
        let (kind, node) = match child.kind() {
            SyntaxKind::DATA_PORT => (FeatureKind::DataPort, child),
            SyntaxKind::EVENT_PORT => (FeatureKind::EventPort, child),
            SyntaxKind::EVENT_DATA_PORT => (FeatureKind::EventDataPort, child),
            SyntaxKind::PARAMETER => (FeatureKind::Parameter, child),
            SyntaxKind::DATA_ACCESS => (FeatureKind::DataAccess, child),
            SyntaxKind::BUS_ACCESS => (FeatureKind::BusAccess, child),
            SyntaxKind::SUBPROGRAM_ACCESS => (FeatureKind::SubprogramAccess, child),
            SyntaxKind::SUBPROGRAM_GROUP_ACCESS => (FeatureKind::SubprogramGroupAccess, child),
            SyntaxKind::FEATURE_GROUP => (FeatureKind::FeatureGroup, child),
            SyntaxKind::ABSTRACT_FEATURE => (FeatureKind::AbstractFeature, child),
            _ => continue,
        };

        let name = match first_ident_token(&node) {
            Some(tok) => Name::new(tok.text()),
            None => continue,
        };

        let direction = extract_direction(&node);

        let access_kind = extract_access_kind(&node);

        let is_refined = node.children().any(|c| c.kind() == SyntaxKind::REFINED_TO);

        let classifier = node
            .children()
            .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
            .and_then(|cr| parse_classifier_ref_node(&cr));

        let array_dimensions = extract_array_dimensions(&node);

        let mut property_associations = Vec::new();
        if let Some(prop_section) = node
            .children()
            .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
        {
            lower_property_associations(&prop_section, tree, &mut property_associations);
        }

        let idx = tree.features.alloc(Feature {
            name,
            kind,
            direction,
            access_kind,
            classifier,
            is_refined,
            array_dimensions,
            property_associations,
        });
        out.push(idx);
    }
}

// ── Subcomponent lowering ──────────────────────────────────────────

fn lower_subcomponents(section: &SyntaxNode, tree: &mut ItemTree, out: &mut Vec<SubcomponentIdx>) {
    for child in section.children() {
        if child.kind() != SyntaxKind::SUBCOMPONENT {
            continue;
        }

        let name = match first_ident_token(&child) {
            Some(tok) => Name::new(tok.text()),
            None => continue,
        };

        let category = match extract_category(&child) {
            Some(c) => c,
            None => continue,
        };

        let is_refined = child.children().any(|c| c.kind() == SyntaxKind::REFINED_TO);

        let classifier = child
            .children()
            .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
            .and_then(|cr| parse_classifier_ref_node(&cr));

        let array_dimensions = extract_array_dimensions(&child);
        let in_modes = extract_in_modes(&child);

        let mut property_associations = Vec::new();
        if let Some(prop_section) = child
            .children()
            .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
        {
            lower_property_associations(&prop_section, tree, &mut property_associations);
        }

        let idx = tree.subcomponents.alloc(SubcomponentItem {
            name,
            category,
            classifier,
            is_refined,
            array_dimensions,
            in_modes,
            property_associations,
        });
        out.push(idx);
    }
}

// ── Connection lowering ────────────────────────────────────────────

fn lower_connections(section: &SyntaxNode, tree: &mut ItemTree, out: &mut Vec<ConnectionIdx>) {
    for child in section.children() {
        let kind = match child.kind() {
            SyntaxKind::PORT_CONNECTION => ConnectionKind::Port,
            SyntaxKind::ACCESS_CONNECTION => ConnectionKind::Access,
            SyntaxKind::FEATURE_GROUP_CONNECTION => ConnectionKind::FeatureGroup,
            SyntaxKind::FEATURE_CONNECTION => ConnectionKind::Feature,
            SyntaxKind::PARAMETER_CONNECTION => ConnectionKind::Parameter,
            _ => continue,
        };

        let name = match first_ident_token(&child) {
            Some(tok) => Name::new(tok.text()),
            None => continue,
        };

        let is_bidirectional = child
            .children_with_tokens()
            .filter_map(|it| it.into_token())
            .any(|tok| tok.kind() == SyntaxKind::BIDI_ARROW);

        let is_refined = child.children().any(|c| c.kind() == SyntaxKind::REFINED_TO);

        // Extract source and destination CONNECTED_ELEMENT nodes
        let mut connected_elements = child
            .children()
            .filter(|c| c.kind() == SyntaxKind::CONNECTED_ELEMENT);

        let src = connected_elements
            .next()
            .and_then(|ce| parse_connected_element(&ce));
        let dst = connected_elements
            .next()
            .and_then(|ce| parse_connected_element(&ce));

        let in_modes = extract_in_modes(&child);

        let mut property_associations = Vec::new();
        if let Some(prop_section) = child
            .children()
            .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
        {
            lower_property_associations(&prop_section, tree, &mut property_associations);
        }

        let idx = tree.connections.alloc(ConnectionItem {
            name,
            kind,
            is_bidirectional,
            is_refined,
            src,
            dst,
            in_modes,
            property_associations,
        });
        out.push(idx);
    }
}

/// Parse a CONNECTED_ELEMENT node into a ConnectedElementRef.
///
/// If the node has two IDENT tokens separated by DOT, it's `subcomponent.feature`.
/// If it has one IDENT token, it's just `feature` on the containing component.
fn parse_connected_element(node: &SyntaxNode) -> Option<ConnectedElementRef> {
    let mut idents: Vec<String> = Vec::new();

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::IDENT => idents.push(tok.text().to_string()),
                k if k.is_keyword() && k != SyntaxKind::SELF_KW => {
                    idents.push(tok.text().to_string());
                }
                _ => {}
            }
        }
    }

    match idents.len() {
        0 => None,
        1 => Some(ConnectedElementRef {
            subcomponent: None,
            through: Vec::new(),
            feature: Name::new(&idents[0]),
        }),
        _ => {
            // What lies between is a path through feature groups; instantiation
            // checks it (REQ-AADL-CONNECTION-END-PATH-001).
            let through = idents[1..idents.len() - 1].iter();
            let through = through.map(|name| Name::new(name)).collect();
            let feature = Name::new(idents.last().expect("idents is non-empty in _ arm"));
            let subcomponent = Name::new(&idents[0]);
            Some(ConnectedElementRef {
                subcomponent: Some(subcomponent),
                through,
                feature,
            })
        }
    }
}

// ── Flow spec lowering ─────────────────────────────────────────────

fn lower_flow_specs(section: &SyntaxNode, tree: &mut ItemTree, out: &mut Vec<FlowSpecIdx>) {
    for child in section.children() {
        if child.kind() != SyntaxKind::FLOW_SPEC {
            continue;
        }

        let name = match first_ident_token(&child) {
            Some(tok) => Name::new(tok.text()),
            None => continue,
        };

        let kind = child
            .children()
            .find(|c| c.kind() == SyntaxKind::FLOW_KIND)
            .and_then(|fk| {
                let text = fk.text().to_string();
                match text.trim() {
                    "source" => Some(FlowKind::Source),
                    "sink" => Some(FlowKind::Sink),
                    "path" => Some(FlowKind::Path),
                    _ => None,
                }
            })
            .unwrap_or(FlowKind::Source);

        // Extract flow endpoint features from FLOW_END nodes
        let flow_ends: Vec<Name> = child
            .children()
            .filter(|c| c.kind() == SyntaxKind::FLOW_END)
            .filter_map(|fe| first_ident_token(&fe).map(|tok| Name::new(tok.text())))
            .collect();

        let (source_feature, sink_feature) = match kind {
            FlowKind::Source => (flow_ends.first().cloned(), None),
            FlowKind::Sink => (flow_ends.first().cloned(), None),
            FlowKind::Path => (flow_ends.first().cloned(), flow_ends.get(1).cloned()),
        };

        let in_modes = extract_in_modes(&child);

        let mut property_associations = Vec::new();
        if let Some(prop_section) = child
            .children()
            .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
        {
            lower_property_associations(&prop_section, tree, &mut property_associations);
        }

        let idx = tree.flow_specs.alloc(FlowSpecItem {
            name,
            kind,
            source_feature,
            sink_feature,
            in_modes,
            property_associations,
        });
        out.push(idx);
    }
}

// ── Flow implementation section lowering ───────────────────────────

fn lower_flow_impl_section(
    section: &SyntaxNode,
    tree: &mut ItemTree,
    e2e_out: &mut Vec<EndToEndFlowIdx>,
    flow_impl_out: &mut Vec<FlowImplIdx>,
) {
    for child in section.children() {
        match child.kind() {
            SyntaxKind::END_TO_END_FLOW => {
                if let Some(idx) = lower_single_end_to_end_flow(&child, tree) {
                    e2e_out.push(idx);
                }
            }
            SyntaxKind::FLOW_IMPL => {
                if let Some(idx) = lower_single_flow_impl(&child, tree) {
                    flow_impl_out.push(idx);
                }
            }
            _ => {}
        }
    }
}

fn lower_single_end_to_end_flow(node: &SyntaxNode, tree: &mut ItemTree) -> Option<EndToEndFlowIdx> {
    let name = first_ident_token(node).map(|tok| Name::new(tok.text()))?;

    // Collect segment names from FLOW_SEGMENT children
    let mut segments = Vec::new();
    for seg in node.children() {
        if seg.kind() == SyntaxKind::FLOW_SEGMENT {
            let seg_text = seg.text().to_string();
            let trimmed = seg_text.trim();
            if !trimmed.is_empty() {
                segments.push(Name::new(trimmed));
            }
        }
    }

    let in_modes = extract_in_modes(node);

    let mut property_associations = Vec::new();
    if let Some(prop_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
    {
        lower_property_associations(&prop_section, tree, &mut property_associations);
    }

    Some(tree.end_to_end_flows.alloc(EndToEndFlowItem {
        name,
        segments,
        in_modes,
        property_associations,
    }))
}

fn lower_single_flow_impl(node: &SyntaxNode, tree: &mut ItemTree) -> Option<FlowImplIdx> {
    let name = first_ident_token(node).map(|tok| Name::new(tok.text()))?;

    let kind = node
        .children()
        .find(|c| c.kind() == SyntaxKind::FLOW_KIND)
        .and_then(|fk| {
            let text = fk.text().to_string();
            match text.trim() {
                "source" => Some(FlowKind::Source),
                "sink" => Some(FlowKind::Sink),
                "path" => Some(FlowKind::Path),
                _ => None,
            }
        })
        .unwrap_or(FlowKind::Source);

    let mut segments = Vec::new();
    for seg in node.children() {
        if seg.kind() == SyntaxKind::FLOW_SEGMENT {
            let seg_text = seg.text().to_string();
            let trimmed = seg_text.trim();
            if !trimmed.is_empty() {
                // Parse "sub.flow" into FlowSegment
                let parts: Vec<&str> = trimmed.splitn(2, '.').collect();
                if parts.len() == 2 {
                    segments.push(FlowSegment {
                        subcomponent: Some(Name::new(parts[0])),
                        element: Name::new(parts[1]),
                    });
                } else {
                    segments.push(FlowSegment {
                        subcomponent: None,
                        element: Name::new(trimmed),
                    });
                }
            }
        }
    }

    let in_modes = extract_in_modes(node);

    let mut property_associations = Vec::new();
    if let Some(prop_section) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROPERTY_SECTION)
    {
        lower_property_associations(&prop_section, tree, &mut property_associations);
    }

    Some(tree.flow_impls.alloc(FlowImplItem {
        name,
        kind,
        segments,
        in_modes,
        property_associations,
    }))
}

// ── Mode lowering ──────────────────────────────────────────────────

fn lower_modes(
    section: &SyntaxNode,
    tree: &mut ItemTree,
    modes: &mut Vec<ModeIdx>,
    transitions: &mut Vec<ModeTransitionIdx>,
) {
    for child in section.children() {
        match child.kind() {
            SyntaxKind::MODE => {
                if let Some(mode_name) = first_ident_token(&child) {
                    let is_initial = child
                        .children_with_tokens()
                        .filter_map(|it| it.into_token())
                        .any(|tok| tok.kind() == SyntaxKind::INITIAL_KW);
                    let idx = tree.modes.alloc(ModeItem {
                        name: Name::new(mode_name.text()),
                        is_initial,
                    });
                    modes.push(idx);
                }
            }
            SyntaxKind::MODE_TRANSITION => {
                if let Some(idx) = lower_mode_transition(&child, tree) {
                    transitions.push(idx);
                }
            }
            _ => {}
        }
    }
}

fn lower_mode_transition(node: &SyntaxNode, tree: &mut ItemTree) -> Option<ModeTransitionIdx> {
    // Mode transitions: [name :] source -[ trigger, ... ]-> destination ;
    // Collect all IDENT tokens and triggers
    let mut idents: Vec<String> = Vec::new();
    let mut triggers = Vec::new();

    // Check for MODE_TRIGGER children. One MODE_TRIGGER holds the whole
    // comma-separated trigger list; a trigger is one or more IDENTs joined
    // by DOT (`port` or `subcomponent.port`, AS5506 §12), kept as one
    // dotted name.
    for child in node.children() {
        if child.kind() == SyntaxKind::MODE_TRIGGER {
            // IDENT, DOT and COMMA only: whitespace and comments drop out.
            let text: String = child
                .children_with_tokens()
                .filter_map(|it| it.into_token())
                .filter(|t| {
                    matches!(
                        t.kind(),
                        SyntaxKind::IDENT | SyntaxKind::DOT | SyntaxKind::COMMA
                    )
                })
                .map(|t| t.text().to_string())
                .collect();
            triggers.extend(text.split(',').map(Name::new));
        }
    }

    // Collect identifiers from the transition itself
    for tok in node.children_with_tokens().filter_map(|it| it.into_token()) {
        if tok.kind() == SyntaxKind::IDENT {
            idents.push(tok.text().to_string());
        }
    }

    // Parse based on number of idents:
    // 2 idents: source, destination (unnamed transition)
    // 3 idents: name, source, destination (named transition)
    match idents.len() {
        2 => Some(tree.mode_transitions.alloc(ModeTransitionItem {
            name: None,
            source: Name::new(&idents[0]),
            triggers,
            destination: Name::new(&idents[1]),
        })),
        n if n >= 3 => Some(tree.mode_transitions.alloc(ModeTransitionItem {
            name: Some(Name::new(&idents[0])),
            source: Name::new(&idents[1]),
            triggers,
            destination: Name::new(&idents[n - 1]),
        })),
        _ => None,
    }
}

// ── Prototype lowering ─────────────────────────────────────────────

fn lower_prototypes(section: &SyntaxNode, tree: &mut ItemTree, out: &mut Vec<PrototypeIdx>) {
    for child in section.children() {
        if child.kind() != SyntaxKind::PROTOTYPE {
            continue;
        }

        let name = match first_ident_token(&child) {
            Some(tok) => Name::new(tok.text()),
            None => continue,
        };

        let category = extract_category(&child);
        let constraining_classifier = child
            .children()
            .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
            .and_then(|cr| parse_classifier_ref_node(&cr));

        let idx = tree.prototypes.alloc(PrototypeItem {
            name,
            category,
            constraining_classifier,
        });
        out.push(idx);
    }
}

// ── Call sequence lowering ─────────────────────────────────────────

fn lower_call_sequences(section: &SyntaxNode, tree: &mut ItemTree, out: &mut Vec<CallSequenceIdx>) {
    for child in section.children() {
        if child.kind() != SyntaxKind::CALL_SEQUENCE {
            continue;
        }

        let name = first_ident_token(&child).map(|tok| Name::new(tok.text()));

        let mut calls = Vec::new();
        for call_node in child.children() {
            if call_node.kind() == SyntaxKind::SUBPROGRAM_CALL
                && let Some(call_name) = first_ident_token(&call_node)
            {
                let called_subprogram = call_node
                    .children()
                    .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
                    .and_then(|cr| parse_classifier_ref_node(&cr));

                let call_idx = tree.subprogram_calls.alloc(SubprogramCallItem {
                    name: Name::new(call_name.text()),
                    called_subprogram,
                });
                calls.push(call_idx);
            }
        }

        let in_modes = extract_in_modes(&child);

        let idx = tree.call_sequences.alloc(CallSequenceItem {
            name,
            calls,
            in_modes,
        });
        out.push(idx);
    }
}

// ── Property association lowering ──────────────────────────────────

fn lower_property_associations(
    section: &SyntaxNode,
    tree: &mut ItemTree,
    out: &mut Vec<PropertyAssociationIdx>,
) {
    for child in section.children() {
        if child.kind() != SyntaxKind::PROPERTY_ASSOCIATION {
            continue;
        }

        if let Some(item) = lower_single_property_association(&child) {
            let idx = tree.property_associations.alloc(item);
            out.push(idx);
        }
    }
}

fn lower_single_property_association(node: &SyntaxNode) -> Option<PropertyAssociationItem> {
    // Extract property reference
    let prop_ref_node = node
        .children()
        .find(|c| c.kind() == SyntaxKind::PROPERTY_REF)?;
    let name = parse_property_ref_node(&prop_ref_node)?;

    // Check for +=> (append) vs => (assign)
    let is_append = node
        .children_with_tokens()
        .filter_map(|it| it.into_token())
        .any(|tok| tok.kind() == SyntaxKind::PLUS_ARROW);

    // Extract the property value as raw text.
    // We collect all value-bearing children between the arrow and the semicolon.
    let value = extract_property_value_text(node);

    // Extract optional `applies to` path
    let applies_to = node
        .children()
        .find(|c| c.kind() == SyntaxKind::APPLIES_TO)
        .map(|at| {
            // Collect the containment path text
            at.children()
                .filter(|c| c.kind() == SyntaxKind::CONTAINMENT_PATH)
                .map(|cp| cp.text().to_string().trim().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        });

    // Extract the optional `in binding (Classifier)` clause: the text of its
    // CLASSIFIER_REF node, whitespace removed.
    let in_binding = node
        .children()
        .find(|c| c.kind() == SyntaxKind::IN_BINDING)
        .and_then(|b| {
            b.children()
                .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
        })
        .map(|c| c.text().to_string().split_whitespace().collect::<String>());

    // Extract modal qualifiers (in modes)
    let in_modes = node
        .children()
        .find(|c| c.kind() == SyntaxKind::MODAL_PROPERTY_VALUE)
        .map(|mpv| extract_mode_names_from_modal(&mpv))
        .unwrap_or_default();

    // Try to lower the property value into a typed PropertyExpr.
    // Find the first value-bearing CST node child of the PROPERTY_ASSOCIATION.
    let typed_value = find_property_value_node(node)
        .and_then(|vn| lower_property_expr(&vn))
        .or_else(|| {
            // Text fallback: parse the raw value string when CST lowering fails.
            if !value.is_empty() {
                parse_property_value_from_text(&value)
            } else {
                None
            }
        });

    let modal_values = extract_modal_values(node);
    let is_constant = node
        .children_with_tokens()
        .any(|t| t.kind() == SyntaxKind::CONSTANT_KW);

    Some(PropertyAssociationItem {
        name,
        value,
        typed_value,
        is_append,
        is_constant,
        in_binding,
        applies_to,
        in_modes,
        modal_values,
    })
}

/// Every value of a modal property association, each with its `in modes`
/// list (REQ-AADL-MODAL-PROPERTY-VALUES-001).
///
/// The values are the comma-separated segments between `=>` and the first of
/// `applies to`, `in binding` or `;`. A list value's own commas sit inside a
/// LIST_VALUE node, so a top-level COMMA token always separates two values.
/// Returns an empty vector when no segment carries `in modes`: a non-modal
/// association keeps its single value in `value` / `typed_value` alone.
fn extract_modal_values(node: &SyntaxNode) -> Vec<ModalPropertyValueItem> {
    #[derive(Default)]
    struct Segment {
        parts: Vec<String>,
        value_node: Option<SyntaxNode>,
        in_modes: Vec<Name>,
    }
    fn finish(seg: Segment) -> ModalPropertyValueItem {
        let value = seg.parts.join(" ");
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        let typed_value = seg
            .value_node
            .as_ref()
            .and_then(lower_property_expr)
            .or_else(|| parse_property_value_from_text(&value));
        ModalPropertyValueItem {
            value,
            typed_value,
            in_modes: seg.in_modes,
        }
    }

    let mut segments = Vec::new();
    let mut current = Segment::default();
    // Before the arrow there is only the property reference and trivia.
    let after_arrow = node
        .children_with_tokens()
        .skip_while(|e| !matches!(e.kind(), SyntaxKind::FAT_ARROW | SyntaxKind::PLUS_ARROW))
        .skip(1);
    for elem in after_arrow {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::SEMICOLON => break,
                SyntaxKind::CONSTANT_KW => {}
                SyntaxKind::COMMA => segments.push(finish(std::mem::take(&mut current))),
                // Trivia too: `finish` normalises the whitespace away.
                _ => current.parts.push(tok.text().to_string()),
            }
        } else if let Some(n) = elem.as_node() {
            match n.kind() {
                SyntaxKind::APPLIES_TO | SyntaxKind::IN_BINDING => break,
                SyntaxKind::MODAL_PROPERTY_VALUE => {
                    current.in_modes = extract_mode_names_from_modal(n);
                }
                SyntaxKind::INTEGER_VALUE
                | SyntaxKind::REAL_VALUE
                | SyntaxKind::STRING_VALUE
                | SyntaxKind::BOOLEAN_VALUE
                | SyntaxKind::LIST_VALUE
                | SyntaxKind::RECORD_VALUE
                | SyntaxKind::RANGE_VALUE
                | SyntaxKind::CLASSIFIER_VALUE
                | SyntaxKind::REFERENCE_VALUE
                | SyntaxKind::COMPUTED_VALUE
                | SyntaxKind::BINARY_EXPR
                | SyntaxKind::PROPERTY_EXPRESSION => {
                    if current.value_node.is_none() {
                        current.value_node = Some(n.clone());
                    }
                    current.parts.push(n.text().to_string());
                }
                _ => current.parts.push(n.text().to_string()),
            }
        }
    }
    segments.push(finish(current));

    if segments.iter().any(|s| !s.in_modes.is_empty()) {
        segments
    } else {
        Vec::new()
    }
}

/// Extract the raw text of the property value from a PROPERTY_ASSOCIATION node.
///
/// The value is everything between the `=>` / `+=>` and the `;` (or `applies`
/// or `in binding`), excluding modal qualifiers for now.
fn extract_property_value_text(node: &SyntaxNode) -> String {
    let mut parts = Vec::new();
    let mut collecting = false;

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            if tok.kind() == SyntaxKind::FAT_ARROW || tok.kind() == SyntaxKind::PLUS_ARROW {
                collecting = true;
                continue;
            }
            if tok.kind() == SyntaxKind::SEMICOLON {
                break;
            }
            // Skip the `constant` keyword that can appear right after =>
            if tok.kind() == SyntaxKind::CONSTANT_KW && collecting {
                continue;
            }
        }
        if collecting {
            // Stop if we hit APPLIES_TO, IN_BINDING, or MODAL_PROPERTY_VALUE
            if let Some(n) = elem.as_node() {
                match n.kind() {
                    SyntaxKind::APPLIES_TO | SyntaxKind::IN_BINDING => break,
                    SyntaxKind::MODAL_PROPERTY_VALUE => break,
                    _ => {
                        parts.push(n.text().to_string());
                        continue;
                    }
                }
            }
            if let Some(tok) = elem.as_token() {
                // Skip whitespace-only tokens for cleaner output
                let text = tok.text();
                if !text.trim().is_empty() {
                    parts.push(text.to_string());
                }
            }
        }
    }

    let raw = parts.join(" ");
    // Normalize whitespace
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Find the first property value CST node within a PROPERTY_ASSOCIATION.
///
/// Looks for value-bearing nodes (INTEGER_VALUE, REAL_VALUE, STRING_VALUE, etc.)
/// that appear after the `=>` / `+=>` token.
fn find_property_value_node(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut past_arrow = false;
    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token()
            && (tok.kind() == SyntaxKind::FAT_ARROW || tok.kind() == SyntaxKind::PLUS_ARROW)
        {
            past_arrow = true;
            continue;
        }
        if past_arrow && let Some(n) = elem.as_node() {
            match n.kind() {
                SyntaxKind::INTEGER_VALUE
                | SyntaxKind::REAL_VALUE
                | SyntaxKind::STRING_VALUE
                | SyntaxKind::BOOLEAN_VALUE
                | SyntaxKind::LIST_VALUE
                | SyntaxKind::RECORD_VALUE
                | SyntaxKind::RANGE_VALUE
                | SyntaxKind::CLASSIFIER_VALUE
                | SyntaxKind::REFERENCE_VALUE
                | SyntaxKind::COMPUTED_VALUE
                | SyntaxKind::BINARY_EXPR
                | SyntaxKind::PROPERTY_EXPRESSION => {
                    return Some(n.clone());
                }
                SyntaxKind::APPLIES_TO
                | SyntaxKind::IN_BINDING
                | SyntaxKind::MODAL_PROPERTY_VALUE => {
                    // Stop searching — we've passed the value region
                    return None;
                }
                _ => {}
            }
        }
    }
    None
}

/// Lower a CST property value node into a typed `PropertyExpr`.
///
/// Handles all property expression node kinds produced by the parser:
/// INTEGER_VALUE, REAL_VALUE, STRING_VALUE, BOOLEAN_VALUE, LIST_VALUE,
/// RECORD_VALUE, RANGE_VALUE, CLASSIFIER_VALUE, REFERENCE_VALUE,
/// COMPUTED_VALUE, and PROPERTY_EXPRESSION (for named values/enums).
///
/// Returns `None` if the node cannot be lowered (the caller should fall back
/// to `PropertyExpr::Opaque`).
fn lower_property_expr(node: &SyntaxNode) -> Option<PropertyExpr> {
    match node.kind() {
        SyntaxKind::INTEGER_VALUE => lower_integer_value(node),
        SyntaxKind::REAL_VALUE => lower_real_value(node),
        SyntaxKind::STRING_VALUE => lower_string_value(node),
        SyntaxKind::BOOLEAN_VALUE => lower_boolean_value(node),
        SyntaxKind::LIST_VALUE => lower_list_value(node),
        SyntaxKind::RECORD_VALUE => lower_record_value(node),
        SyntaxKind::RANGE_VALUE => lower_range_value(node),
        SyntaxKind::CLASSIFIER_VALUE => lower_classifier_value(node),
        SyntaxKind::REFERENCE_VALUE => lower_reference_value(node),
        SyntaxKind::COMPUTED_VALUE => lower_computed_value(node),
        SyntaxKind::PROPERTY_EXPRESSION => lower_named_value(node),
        SyntaxKind::BINARY_EXPR => Some(lower_binary_expr(node)),
        _ => None,
    }
}

/// Lower a BINARY_EXPR node — `lhs (+|-|*|/) rhs` (#546).
///
/// Arithmetic is not AADL ([`crate::property_arith`]), so the expression is
/// NOT evaluated: the whole tree is kept as a `BinaryOp`, which the property
/// map treats as absent and `property_rules` reports. It is never cut down
/// to its first operand. An operand a parse error left unlowerable is kept
/// as `Opaque`, so the value is still recognised as arithmetic.
fn lower_binary_expr(node: &SyntaxNode) -> PropertyExpr {
    // The parser bumps exactly one operator token directly into each
    // BINARY_EXPR (operands, and their signs, are child nodes), so the first
    // `+`, `-` or `/` token is the operator and its absence means `*`. A
    // separate `STAR` arm would be indistinguishable from that default.
    let op = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find_map(|t| match t.kind() {
            SyntaxKind::PLUS => Some(BinaryOpKind::Add),
            SyntaxKind::MINUS => Some(BinaryOpKind::Sub),
            SyntaxKind::SLASH => Some(BinaryOpKind::Div),
            _ => None,
        })
        .unwrap_or(BinaryOpKind::Mul);
    let operand = |n: Option<SyntaxNode>| {
        let opaque = |t: String| PropertyExpr::Opaque(t.trim().to_string());
        match n {
            Some(n) => lower_property_expr(&n).unwrap_or_else(|| opaque(n.text().to_string())),
            None => opaque(String::new()),
        }
    };
    // Every child node is an operand: a parse error's ERROR node is kept
    // as `Opaque` rather than skipped, so a bad left operand never lets the
    // right one take its place.
    let mut operands = node.children();
    let lhs = operand(operands.next());
    let rhs = operand(operands.next());
    PropertyExpr::BinaryOp {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// Lower an INTEGER_VALUE node.
///
/// Structure: INTEGER_LIT [IDENT(unit)]
/// The parser may also produce a signed wrapper: PROPERTY_EXPRESSION → PLUS/MINUS INTEGER_VALUE
fn lower_integer_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    let mut int_text: Option<String> = None;
    let mut unit: Option<Name> = None;
    let mut sign: i64 = 1;

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::INTEGER_LIT => {
                    int_text = Some(tok.text().to_string());
                }
                SyntaxKind::IDENT => {
                    unit = Some(Name::new(tok.text()));
                }
                SyntaxKind::MINUS => {
                    sign = -1;
                }
                SyntaxKind::PLUS => {
                    sign = 1;
                }
                _ => {}
            }
        }
    }

    let text = int_text?;
    let val = parse_aadl_integer(&text)?;
    let val = val * sign;

    if let Some(u) = unit {
        Some(PropertyExpr::Integer(val, Some(u)))
    } else {
        Some(PropertyExpr::Integer(val, None))
    }
}

/// Parse an AADL integer literal.
///
/// Supports decimal and based literals like `16#FF#`.
fn parse_aadl_integer(s: &str) -> Option<i64> {
    let s = s.replace('_', "");
    // Check for based notation: base#digits#
    if let Some(hash_pos) = s.find('#') {
        let base_str = &s[..hash_pos];
        let rest = &s[hash_pos + 1..];
        if let Some(end_hash) = rest.find('#') {
            let digits = &rest[..end_hash];
            let base = base_str.parse::<u32>().ok()?;
            return i64::from_str_radix(digits, base).ok();
        }
    }
    s.parse::<i64>().ok()
}

/// Parse an AADL numeric literal (integer or real) into an `i64`.
///
/// Handles all AADL literal forms:
/// - Plain decimal: `1000`
/// - With underscores: `1_000`
/// - Based integer: `16#FF#`
/// - Decimal real: `3.14` (truncated to integer)
///
/// Returns `1` if the string cannot be parsed.
fn parse_aadl_integer_or_real(s: &str) -> i64 {
    let s = s.replace('_', "");
    // Try based integer: base#digits#
    if let Some(hash_pos) = s.find('#') {
        let base_str = &s[..hash_pos];
        let rest = &s[hash_pos + 1..];
        if let Some(end_hash) = rest.find('#') {
            let digits = &rest[..end_hash];
            if let Ok(base) = base_str.parse::<u32>()
                && let Ok(val) = i64::from_str_radix(digits, base)
            {
                return val;
            }
        }
    }
    // Try integer first, then float (truncated)
    if let Ok(v) = s.parse::<i64>() {
        return v;
    }
    if let Ok(v) = s.parse::<f64>() {
        return v as i64;
    }
    1
}

/// Lower a REAL_VALUE node.
///
/// Structure: REAL_LIT [IDENT(unit)]
fn lower_real_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    let mut real_text: Option<String> = None;
    let mut unit: Option<Name> = None;
    let mut negative = false;

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::REAL_LIT => {
                    real_text = Some(tok.text().to_string());
                }
                SyntaxKind::IDENT => {
                    unit = Some(Name::new(tok.text()));
                }
                SyntaxKind::MINUS => {
                    negative = true;
                }
                _ => {}
            }
        }
    }

    let text = real_text?;
    let display = if negative { format!("-{}", text) } else { text };

    if let Some(u) = unit {
        Some(PropertyExpr::Real(display, Some(u)))
    } else {
        Some(PropertyExpr::Real(display, None))
    }
}

/// Lower a STRING_VALUE node.
///
/// Structure: STRING_LIT
fn lower_string_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    for tok in node.children_with_tokens().filter_map(|it| it.into_token()) {
        if tok.kind() == SyntaxKind::STRING_LIT {
            let raw = tok.text();
            // Strip surrounding quotes
            let unquoted = if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
                &raw[1..raw.len() - 1]
            } else {
                raw
            };
            return Some(PropertyExpr::StringLit(unquoted.to_string()));
        }
    }
    None
}

/// Lower a BOOLEAN_VALUE node.
///
/// Structure: TRUE_KW | FALSE_KW | NOT_KW BOOLEAN_VALUE
fn lower_boolean_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    // Check for `not` prefix
    let mut has_not = false;
    for tok in node.children_with_tokens().filter_map(|it| it.into_token()) {
        match tok.kind() {
            SyntaxKind::NOT_KW => {
                has_not = true;
            }
            SyntaxKind::TRUE_KW => {
                return Some(PropertyExpr::Boolean(!has_not));
            }
            SyntaxKind::FALSE_KW => {
                return Some(PropertyExpr::Boolean(has_not));
            }
            _ => {}
        }
    }
    // If there are child nodes (e.g., `not` wrapping another boolean expression)
    for child in node.children() {
        if child.kind() == SyntaxKind::BOOLEAN_VALUE
            && let Some(PropertyExpr::Boolean(val)) = lower_boolean_value(&child)
        {
            return Some(PropertyExpr::Boolean(if has_not { !val } else { val }));
        }
    }
    None
}

/// Lower a LIST_VALUE node.
///
/// Structure: L_PAREN [property_expression, ...] R_PAREN
fn lower_list_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    let mut items = Vec::new();
    for child in node.children() {
        // An element that does not lower (a parse error's ERROR node among
        // them) is kept as `Opaque`, never dropped: the list keeps its length.
        let expr = lower_property_expr(&child)
            .unwrap_or_else(|| PropertyExpr::Opaque(child.text().to_string().trim().to_string()));
        items.push(expr);
    }
    Some(PropertyExpr::List(items))
}

/// Lower a RECORD_VALUE node.
///
/// Structure: L_BRACKET [RECORD_FIELD ...] R_BRACKET
/// RECORD_FIELD: IDENT FAT_ARROW property_expression SEMICOLON
fn lower_record_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    let mut fields = Vec::new();
    for child in node.children() {
        if child.kind() == SyntaxKind::RECORD_FIELD {
            let field_name = first_ident_token(&child).map(|t| Name::new(t.text()));
            // Find the value node within the record field
            let field_value = child
                .children()
                .find_map(|c| lower_property_expr(&c))
                .unwrap_or_else(|| {
                    // Fallback: extract text after => as opaque
                    let text = child.text().to_string();
                    PropertyExpr::Opaque(text.trim().to_string())
                });
            if let Some(name) = field_name {
                fields.push((name, field_value));
            }
        }
    }
    Some(PropertyExpr::Record(fields))
}

/// Lower one bound (or the delta) of a range.
///
/// A range bound is a signed literal or a signed constant in AADL. A
/// parenthesised bound, `(1 ms) .. 2 ms`, is a grouping, which AADL has no
/// term for (it was a parse error before #546): it is kept as a `1 * (…)`
/// `BinaryOp` so the whole value is rejected like any other arithmetic,
/// never read through its other bound.
fn lower_range_bound(node: &SyntaxNode) -> Option<PropertyExpr> {
    let bound = lower_property_expr(node)?;
    if node.kind() == SyntaxKind::LIST_VALUE {
        return Some(PropertyExpr::BinaryOp {
            op: BinaryOpKind::Mul,
            lhs: Box::new(PropertyExpr::Integer(1, None)),
            rhs: Box::new(bound),
        });
    }
    Some(bound)
}

/// Lower a RANGE_VALUE node.
///
/// Structure: property_expression DOT_DOT property_expression [DELTA_VALUE]
/// DELTA_VALUE: DELTA_KW property_expression
fn lower_range_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    let mut value_nodes: Vec<SyntaxNode> = Vec::new();
    let mut delta_node: Option<SyntaxNode> = None;

    for child in node.children() {
        if child.kind() == SyntaxKind::DELTA_VALUE {
            delta_node = Some(child);
        } else {
            // Every other child is a bound, a parse error's ERROR node
            // included, so it becomes an `Opaque` bound rather than
            // shifting the next bound into its place.
            value_nodes.push(child);
        }
    }

    // We need at least two value nodes (min and max)
    if value_nodes.len() < 2 {
        // Might be that the min is a token directly in the range node
        // (e.g., `10 .. 20` where 10 is the leading token before the range was created)
        // Try to extract them from the full node
        return lower_range_from_tokens(node);
    }

    // Since #546 each bound is its own value node — a signed literal
    // (`-180`) keeps its sign, and an arithmetic bound is a whole
    // BINARY_EXPR that lowers to a rejected `BinaryOp`.
    let min_expr = lower_range_bound(&value_nodes[0]).unwrap_or_else(|| {
        PropertyExpr::Opaque(value_nodes[0].text().to_string().trim().to_string())
    });
    let max_expr = lower_range_bound(&value_nodes[1]).unwrap_or_else(|| {
        PropertyExpr::Opaque(value_nodes[1].text().to_string().trim().to_string())
    });

    let delta = delta_node.and_then(|dn| {
        dn.children()
            .find_map(|c| lower_range_bound(&c))
            .map(Box::new)
    });

    Some(PropertyExpr::Range {
        min: Box::new(min_expr),
        max: Box::new(max_expr),
        delta,
    })
}

/// Lower a range value by parsing tokens directly.
///
/// Handles the case where the range node contains the min value as tokens
/// (e.g., INTEGER_LIT [IDENT] DOT_DOT ...) rather than as a child node.
fn lower_range_from_tokens(node: &SyntaxNode) -> Option<PropertyExpr> {
    // The RANGE_VALUE node was created by the parser wrapping everything:
    //   INTEGER_LIT [IDENT] DOT_DOT property_expression [DELTA_VALUE]
    // or
    //   REAL_LIT [IDENT] DOT_DOT property_expression [DELTA_VALUE]
    //
    // The min value's tokens are directly in this node, while the max
    // is a child node.

    let mut min_num: Option<String> = None;
    let mut min_unit: Option<Name> = None;
    let mut min_is_real = false;
    let mut min_sign: i64 = 1;
    let mut past_dot_dot = false;

    let mut max_expr: Option<PropertyExpr> = None;
    let mut delta_expr: Option<PropertyExpr> = None;

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::INTEGER_LIT if !past_dot_dot => {
                    min_num = Some(tok.text().to_string());
                    min_is_real = false;
                }
                SyntaxKind::REAL_LIT if !past_dot_dot => {
                    min_num = Some(tok.text().to_string());
                    min_is_real = true;
                }
                SyntaxKind::IDENT if !past_dot_dot && min_num.is_some() => {
                    min_unit = Some(Name::new(tok.text()));
                }
                SyntaxKind::MINUS if !past_dot_dot && min_num.is_none() => {
                    min_sign = -1;
                }
                SyntaxKind::DOT_DOT => {
                    past_dot_dot = true;
                }
                _ => {}
            }
        }
        if let Some(n) = elem.as_node()
            && past_dot_dot
        {
            if n.kind() == SyntaxKind::DELTA_VALUE {
                delta_expr = n.children().find_map(|c| lower_property_expr(&c));
            } else if max_expr.is_none() {
                max_expr = lower_property_expr(n);
            }
        }
    }

    let min = {
        let num_text = min_num?;
        if min_is_real {
            let display = if min_sign < 0 {
                format!("-{}", num_text)
            } else {
                num_text
            };
            PropertyExpr::Real(display, min_unit)
        } else {
            // Prior code used `unwrap_or(0)` here, silently substituting
            // `0` for any integer literal that didn't fit in i64 — a range
            // like `-9999999999999999999 .. 10` would lower to a range
            // starting at 0 with zero diagnostic. Preserve the original
            // literal as Opaque so analyses can detect the overflow
            // instead of consuming a forged bound.
            match parse_aadl_integer(&num_text).and_then(|v| v.checked_mul(min_sign)) {
                Some(val) => PropertyExpr::Integer(val, min_unit),
                None => PropertyExpr::Opaque(format!(
                    "{}{}",
                    if min_sign < 0 { "-" } else { "" },
                    num_text
                )),
            }
        }
    };

    let max = max_expr.unwrap_or_else(|| PropertyExpr::Opaque("?".to_string()));

    Some(PropertyExpr::Range {
        min: Box::new(min),
        max: Box::new(max),
        delta: delta_expr.map(Box::new),
    })
}

/// Lower a CLASSIFIER_VALUE node.
///
/// Structure: CLASSIFIER_KW L_PAREN CLASSIFIER_REF R_PAREN
fn lower_classifier_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    let cr = node
        .children()
        .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
        .and_then(|cr| parse_classifier_ref_node(&cr))?;
    Some(PropertyExpr::ClassifierValue(cr))
}

/// Lower a REFERENCE_VALUE node.
///
/// Structure: REFERENCE_KW L_PAREN CONTAINMENT_PATH R_PAREN
fn lower_reference_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    let path = node
        .children()
        .find(|c| c.kind() == SyntaxKind::CONTAINMENT_PATH)
        .map(|cp| cp.text().to_string().trim().to_string())
        .unwrap_or_default();
    Some(PropertyExpr::ReferenceValue(path))
}

/// Lower a COMPUTED_VALUE node.
///
/// Structure: COMPUTE_KW L_PAREN IDENT R_PAREN
fn lower_computed_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    // Find the IDENT inside (skip the compute keyword)
    let mut past_lparen = false;
    for tok in node.children_with_tokens().filter_map(|it| it.into_token()) {
        match tok.kind() {
            SyntaxKind::L_PAREN => {
                past_lparen = true;
            }
            SyntaxKind::IDENT if past_lparen => {
                return Some(PropertyExpr::ComputedValue(Name::new(tok.text())));
            }
            _ => {}
        }
    }
    None
}

/// Lower a PROPERTY_EXPRESSION node (named/enum values).
///
/// Structure: IDENT [COLON_COLON IDENT ...] (for qualified property constant refs)
/// or: PLUS/MINUS property_expression (signed value wrapper)
///
/// A bare IDENT in property context is treated as an enum literal.
/// A qualified reference like `PS::Const` is also treated as an enum/named value.
fn lower_named_value(node: &SyntaxNode) -> Option<PropertyExpr> {
    // Check if this is a signed wrapper (PLUS/MINUS followed by a child expr)
    let first_tok = node
        .children_with_tokens()
        .filter_map(|it| it.into_token())
        .next();

    if let Some(ref tok) = first_tok
        && (tok.kind() == SyntaxKind::PLUS || tok.kind() == SyntaxKind::MINUS)
    {
        // Signed value wrapper — find the inner expression
        let sign_negative = tok.kind() == SyntaxKind::MINUS;
        for child in node.children() {
            if let Some(inner) = lower_property_expr(&child) {
                // `-(…)` signs a parenthesised group, which AADL has no
                // term for (#546): it is arithmetic, kept whole and
                // rejected, never a negated list or a dropped sign.
                if child.kind() == SyntaxKind::LIST_VALUE {
                    return Some(PropertyExpr::BinaryOp {
                        op: BinaryOpKind::Mul,
                        lhs: Box::new(PropertyExpr::Integer(
                            if sign_negative { -1 } else { 1 },
                            None,
                        )),
                        rhs: Box::new(inner),
                    });
                }
                return Some(apply_sign(inner, sign_negative));
            }
        }
        return None;
    }

    // Collect all identifiers and separators to form the name
    let mut idents: Vec<String> = Vec::new();
    for tok in node.children_with_tokens().filter_map(|it| it.into_token()) {
        match tok.kind() {
            SyntaxKind::IDENT => idents.push(tok.text().to_string()),
            k if k.is_keyword() => idents.push(tok.text().to_string()),
            _ => {}
        }
    }

    if idents.is_empty() {
        return None;
    }

    // A single identifier is an enum literal
    // Multiple identifiers (qualified) are joined with "::"
    let full_name = idents.join("::");
    Some(PropertyExpr::Enum(Name::new(&full_name)))
}

/// Apply a sign to a property expression (negate integers/reals).
///
/// A signed constant (`-Some_Constant`, OSATE's `SignedConstant`) is legal
/// AADL and lowers to its `Enum` name with the sign, `-` first: instantiation
/// negates the constant's value when it puts it there.
fn apply_sign(expr: PropertyExpr, negative: bool) -> PropertyExpr {
    if !negative {
        return expr;
    }
    match expr {
        PropertyExpr::Integer(val, unit) => PropertyExpr::Integer(-val, unit),
        PropertyExpr::Real(val, unit) => {
            if let Some(stripped) = val.strip_prefix('-') {
                PropertyExpr::Real(stripped.to_string(), unit)
            } else {
                PropertyExpr::Real(format!("-{}", val), unit)
            }
        }
        PropertyExpr::Enum(name) => PropertyExpr::Enum(Name::new(&format!("-{name}"))),
        other => other,
    }
}

/// Parse a PROPERTY_REF node into a PropertyRef.
///
/// Formats:
/// - `PropName` → unqualified
/// - `PropSet::PropName` → qualified
fn parse_property_ref_node(node: &SyntaxNode) -> Option<PropertyRef> {
    let mut idents: Vec<String> = Vec::new();
    let mut has_colon_colon = false;

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::IDENT => idents.push(tok.text().to_string()),
                SyntaxKind::COLON_COLON => has_colon_colon = true,
                k if k.is_keyword() => idents.push(tok.text().to_string()),
                _ => {}
            }
        }
    }

    match (idents.len(), has_colon_colon) {
        (1, false) => Some(PropertyRef {
            property_set: None,
            property_name: Name::new(&idents[0]),
        }),
        (2, true) => Some(PropertyRef {
            property_set: Some(Name::new(&idents[0])),
            property_name: Name::new(&idents[1]),
        }),
        _ => {
            if !idents.is_empty() {
                Some(PropertyRef {
                    property_set: None,
                    property_name: Name::new(
                        idents.last().expect("idents is non-empty (checked above)"),
                    ),
                })
            } else {
                None
            }
        }
    }
}

// ── Helper functions ───────────────────────────────────────────────

fn first_ident_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|it| it.into_token())
        .find(|tok| tok.kind() == SyntaxKind::IDENT)
}

/// The name of a package, all of it: `Lib::Sw` is not `Lib`.
fn package_name(node: &SyntaxNode) -> Option<Name> {
    let name = node.children().find(|c| c.kind() == SyntaxKind::NAME)?;
    Some(Name::new(&path_text(&name)))
}

/// The text of a name with `::` or `.` in it, without spaces and comments.
fn path_text(node: &SyntaxNode) -> String {
    node.children_with_tokens()
        .filter_map(|it| it.into_token())
        .filter(|tok| !tok.kind().is_trivia())
        .map(|tok| tok.text().to_string())
        .collect()
}

/// Extract name from a node that may contain the IDENT directly
/// or via a NAME child node.
fn extract_name_text(node: &SyntaxNode) -> Option<Name> {
    // First try: NAME child node containing IDENT(s)
    for child in node.children() {
        if child.kind() == SyntaxKind::NAME {
            let text = child
                .children_with_tokens()
                .filter_map(|it| it.into_token())
                .find(|tok| tok.kind() == SyntaxKind::IDENT)?;
            return Some(Name::new(text.text()));
        }
    }
    // Fallback: direct IDENT token child
    first_ident_token(node).map(|tok| Name::new(tok.text()))
}

fn extract_decl_name(node: &SyntaxNode) -> Option<Name> {
    // Component types/impls have IDENT directly as children
    first_ident_token(node).map(|tok| Name::new(tok.text()))
}

fn extract_impl_name(node: &SyntaxNode) -> Option<Name> {
    // In a COMPONENT_IMPL, the impl name is the IDENT after the DOT
    let mut saw_dot = false;
    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            if tok.kind() == SyntaxKind::DOT {
                saw_dot = true;
            } else if saw_dot && tok.kind() == SyntaxKind::IDENT {
                return Some(Name::new(tok.text()));
            }
        }
    }
    None
}

fn extract_category(node: &SyntaxNode) -> Option<ComponentCategory> {
    let cat_node = node
        .children()
        .find(|c| c.kind() == SyntaxKind::COMPONENT_CATEGORY)?;
    let text = cat_node.text().to_string();
    parse_category(&text)
}

fn parse_category(text: &str) -> Option<ComponentCategory> {
    // AADL is case-insensitive (AS5506 §15). The lexer's keyword lookup
    // already lowercases, but this matcher reads raw CST text — `SYSTEM`
    // must match like `system`, otherwise the whole declaration is
    // silently dropped from the item tree and instantiation comes back
    // empty (#235).
    let normalized: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    match normalized.as_str() {
        "system" => Some(ComponentCategory::System),
        "process" => Some(ComponentCategory::Process),
        "thread" => Some(ComponentCategory::Thread),
        "thread group" => Some(ComponentCategory::ThreadGroup),
        "processor" => Some(ComponentCategory::Processor),
        "virtual processor" => Some(ComponentCategory::VirtualProcessor),
        "memory" => Some(ComponentCategory::Memory),
        "bus" => Some(ComponentCategory::Bus),
        "virtual bus" => Some(ComponentCategory::VirtualBus),
        "device" => Some(ComponentCategory::Device),
        "subprogram" => Some(ComponentCategory::Subprogram),
        "subprogram group" => Some(ComponentCategory::SubprogramGroup),
        "data" => Some(ComponentCategory::Data),
        "abstract" => Some(ComponentCategory::Abstract),
        _ => None,
    }
}

fn extract_direction(node: &SyntaxNode) -> Option<Direction> {
    let dir_node = node
        .children()
        .find(|c| c.kind() == SyntaxKind::DIRECTION)?;
    let text = dir_node.text().to_string();
    // Case-insensitive like parse_category — `IN OUT` ≡ `in out` (#235).
    let normalized: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    match normalized.as_str() {
        "in" => Some(Direction::In),
        "out" => Some(Direction::Out),
        "in out" => Some(Direction::InOut),
        _ => None,
    }
}

/// Extract `provides` or `requires` from an access feature node.
fn extract_access_kind(node: &SyntaxNode) -> Option<AccessKind> {
    for tok in node.children_with_tokens().filter_map(|it| it.into_token()) {
        match tok.kind() {
            SyntaxKind::PROVIDES_KW => return Some(AccessKind::Provides),
            SyntaxKind::REQUIRES_KW => return Some(AccessKind::Requires),
            _ => {}
        }
    }
    None
}

/// Extract array dimensions from ARRAY_DIMENSION child nodes.
fn extract_array_dimensions(node: &SyntaxNode) -> Vec<ArrayDimension> {
    let mut dims = Vec::new();
    for child in node.children() {
        if child.kind() == SyntaxKind::ARRAY_DIMENSION {
            let size = child
                .children()
                .find(|c| c.kind() == SyntaxKind::ARRAY_SIZE)
                .map(|size_node| {
                    let text: String = size_node.text().to_string();
                    let text: String = text.split_whitespace().collect();
                    match text.replace('_', "").parse() {
                        Ok(n) => ArraySize::Literal(n),
                        // Not a plain number: the name of a property constant,
                        // or something that instantiation reports.
                        Err(_) => ArraySize::PropertyConstant(match text.split_once("::") {
                            Some((set, name)) => PropertyRef {
                                property_set: Some(Name::new(set)),
                                property_name: Name::new(name),
                            },
                            None => PropertyRef {
                                property_set: None,
                                property_name: Name::new(&text),
                            },
                        }),
                    }
                });
            dims.push(ArrayDimension { size });
        }
    }
    dims
}

/// Extract `in modes (m1, m2)` clause from a node.
fn extract_in_modes(node: &SyntaxNode) -> Vec<Name> {
    // Look for MODAL_PROPERTY_VALUE or a pattern of `in modes (...)` tokens
    for child in node.children() {
        if child.kind() == SyntaxKind::MODAL_PROPERTY_VALUE {
            return extract_mode_names_from_modal(&child);
        }
    }
    // Also look for inline `in modes` at token level
    let mut in_modes = false;
    let mut in_parens = false;
    let mut modes = Vec::new();
    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::MODES_KW => in_modes = true,
                SyntaxKind::L_PAREN if in_modes => in_parens = true,
                SyntaxKind::R_PAREN if in_parens => {
                    return modes;
                }
                SyntaxKind::IDENT if in_parens => {
                    modes.push(Name::new(tok.text()));
                }
                _ => {}
            }
        }
    }
    modes
}

/// Extract mode names from a MODAL_PROPERTY_VALUE node.
fn extract_mode_names_from_modal(node: &SyntaxNode) -> Vec<Name> {
    let mut modes = Vec::new();
    let mut in_parens = false;
    for tok in node.children_with_tokens().filter_map(|it| it.into_token()) {
        match tok.kind() {
            SyntaxKind::L_PAREN => in_parens = true,
            SyntaxKind::R_PAREN => break,
            SyntaxKind::IDENT if in_parens => {
                modes.push(Name::new(tok.text()));
            }
            _ => {}
        }
    }
    modes
}

fn extract_inverse_of(node: &SyntaxNode) -> Option<ClassifierRef> {
    // Look for INVERSE_KW followed by OF_KW followed by CLASSIFIER_REF
    let mut saw_inverse = false;
    for child in node.children_with_tokens() {
        if let Some(tok) = child.as_token()
            && tok.kind() == SyntaxKind::INVERSE_KW
        {
            saw_inverse = true;
        }
        if saw_inverse
            && let Some(n) = child.as_node()
            && n.kind() == SyntaxKind::CLASSIFIER_REF
        {
            return parse_classifier_ref_node(n);
        }
    }
    None
}

fn extract_classifier_ref_from_child(node: &SyntaxNode) -> Option<ClassifierRef> {
    node.children()
        .find(|c| c.kind() == SyntaxKind::CLASSIFIER_REF)
        .and_then(|cr| parse_classifier_ref_node(&cr))
}

/// Parse a CLASSIFIER_REF node into a ClassifierRef.
///
/// Formats:
/// - `Name` → type_only
/// - `Pkg::Name` → qualified
/// - `Name.Impl` → implementation (no package)
/// - `Pkg::Name.Impl` → implementation (with package)
fn parse_classifier_ref_node(node: &SyntaxNode) -> Option<ClassifierRef> {
    let mut idents: Vec<String> = Vec::new();
    let mut has_impl = false;

    for elem in node.children_with_tokens() {
        if let Some(tok) = elem.as_token() {
            match tok.kind() {
                SyntaxKind::DOT => has_impl = true,
                k if k == SyntaxKind::IDENT || k.is_keyword() => {
                    idents.push(tok.text().to_string());
                }
                _ => {}
            }
        }
    }

    // `Pkg::Sub::Name.Impl`: what stands before the name is the package.
    let implementation = if has_impl && idents.len() > 1 {
        idents.pop()
    } else {
        None
    };
    let type_name = Name::new(&idents.pop()?);
    let package = (!idents.is_empty()).then(|| Name::new(&idents.join("::")));
    Some(ClassifierRef {
        package,
        type_name,
        impl_name: implementation.as_deref().map(Name::new),
    })
}

// ── Text fallback parser ──────────────────────────────────────────

/// Parse a property value from its raw text representation.
///
/// This is the fallback path used when CST-based lowering does not produce
/// a typed `PropertyExpr` — for example when the parser did not emit a
/// value node for a complex expression.  The function recognises:
///
/// - Records: `[field => value; field => value; ...]`
/// - Lists:   `(elem, elem, ...)`  (including nested lists)
/// - Integers (with optional unit): `42`, `10 ms`
/// - Reals (with optional unit):    `3.14`, `1.0E-3 Hz`
/// - Booleans: `true`, `false`
/// - String literals: `"hello"`
/// - Classifier values: `classifier (Pkg::Type)`
/// - Reference values:  `reference (path)`
/// - Ranges:            `lo .. hi`
/// - `value(Name)` references
/// - Enumeration / named values (bare identifiers)
///
/// Returns `None` only when the input is empty or entirely whitespace.
pub fn parse_property_value_from_text(text: &str) -> Option<PropertyExpr> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Record: [ field => value; ... ]
    if text.starts_with('[') && text.ends_with(']') {
        return parse_record_from_text(text);
    }

    // List: ( elem, elem, ... )
    if text.starts_with('(') && text.ends_with(')') {
        return parse_list_from_text(text);
    }

    // classifier (...)
    if let Some(rest) = text.strip_prefix("classifier")
        && let Some(rest) = rest.trim_start().strip_prefix('(')
        && let Some(inner) = rest.strip_suffix(')')
    {
        let inner = inner.trim();
        if let Some(cr) = parse_classifier_ref_text(inner) {
            return Some(PropertyExpr::ClassifierValue(cr));
        }
    }

    // reference (...)
    if let Some(rest) = text.strip_prefix("reference")
        && let Some(rest) = rest.trim_start().strip_prefix('(')
        && let Some(inner) = rest.strip_suffix(')')
    {
        return Some(PropertyExpr::ReferenceValue(inner.trim().to_string()));
    }

    // compute (...)
    if let Some(rest) = text.strip_prefix("compute")
        && let Some(rest) = rest.trim_start().strip_prefix('(')
        && let Some(inner) = rest.strip_suffix(')')
    {
        return Some(PropertyExpr::ComputedValue(Name::new(inner.trim())));
    }

    // value(Name)
    if let Some(rest) = text.strip_prefix("value")
        && let Some(rest) = rest.trim_start().strip_prefix('(')
        && let Some(inner) = rest.strip_suffix(')')
    {
        return Some(PropertyExpr::ValueRef(Name::new(inner.trim())));
    }

    // String literal
    if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 {
        let inner = &text[1..text.len() - 1];
        return Some(PropertyExpr::StringLit(inner.to_string()));
    }

    // Boolean
    match text.to_lowercase().as_str() {
        "true" => return Some(PropertyExpr::Boolean(true)),
        "false" => return Some(PropertyExpr::Boolean(false)),
        _ => {}
    }

    // Range: expr .. expr [delta expr]
    if let Some(range) = try_parse_range_from_text(text) {
        return Some(range);
    }

    // Integer with optional unit (must come after range check)
    if let Some(expr) = try_parse_numeric_from_text(text) {
        return Some(expr);
    }

    // Enumeration / named value: bare identifier(s), possibly qualified
    if text
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == ':')
    {
        return Some(PropertyExpr::Enum(Name::new(text)));
    }

    // Unable to parse — return Opaque so it is not lost
    Some(PropertyExpr::Opaque(text.to_string()))
}

/// Parse a record from text: `[field => value; field => value; ...]`
fn parse_record_from_text(text: &str) -> Option<PropertyExpr> {
    let inner = text
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))?
        .trim();

    if inner.is_empty() {
        return Some(PropertyExpr::Record(Vec::new()));
    }

    let mut fields = Vec::new();
    for entry in split_record_fields(inner) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        // Each entry is "field => value"
        if let Some(arrow_pos) = entry.find("=>") {
            let field_name = entry[..arrow_pos].trim();
            let field_value_text = entry[arrow_pos + 2..].trim();
            if !field_name.is_empty() {
                let value = parse_property_value_from_text(field_value_text)
                    .unwrap_or_else(|| PropertyExpr::Opaque(field_value_text.to_string()));
                fields.push((Name::new(field_name), value));
            }
        }
    }

    Some(PropertyExpr::Record(fields))
}

/// Split record field entries by semicolons, respecting nested brackets and
/// parentheses so that `[a => [x => 1;]; b => 2;]` splits correctly.
fn split_record_fields(s: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32; // tracks [ ] and ( ) nesting

    for ch in s.chars() {
        match ch {
            '[' | '(' => {
                depth += 1;
                current.push(ch);
            }
            ']' | ')' => {
                depth -= 1;
                current.push(ch);
            }
            ';' if depth == 0 => {
                entries.push(std::mem::take(&mut current));
            }
            _ => {
                current.push(ch);
            }
        }
    }
    // Trailing content after last semicolon (if any)
    let trailing = current.trim().to_string();
    if !trailing.is_empty() {
        entries.push(trailing);
    }
    entries
}

/// Parse a list from text: `(elem, elem, ...)`
///
/// Handles nested lists by respecting parenthesis depth when splitting
/// on commas.
fn parse_list_from_text(text: &str) -> Option<PropertyExpr> {
    let inner = text
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))?
        .trim();

    if inner.is_empty() {
        return Some(PropertyExpr::List(Vec::new()));
    }

    let parts = split_list_elements(inner);
    let items: Vec<PropertyExpr> = parts
        .iter()
        .map(|part| {
            let part = part.trim();
            parse_property_value_from_text(part)
                .unwrap_or_else(|| PropertyExpr::Opaque(part.to_string()))
        })
        .collect();
    Some(PropertyExpr::List(items))
}

/// Split list elements by commas, respecting nested parentheses and
/// brackets so that `(1, 2), (3, 4)` splits into two elements.
fn split_list_elements(s: &str) -> Vec<String> {
    let mut elements = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32; // tracks ( ) and [ ] nesting

    for ch in s.chars() {
        match ch {
            '(' | '[' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                elements.push(std::mem::take(&mut current));
            }
            _ => {
                current.push(ch);
            }
        }
    }
    if !current.is_empty() {
        elements.push(current);
    }
    elements
}

/// Try to parse a range expression from text: `lo .. hi [delta d]`
fn try_parse_range_from_text(text: &str) -> Option<PropertyExpr> {
    // Find `..` not inside parentheses/brackets
    let dot_dot_pos = find_top_level(text, "..")?;

    let lo_text = text[..dot_dot_pos].trim();
    let rest = text[dot_dot_pos + 2..].trim();

    // Check for delta
    let (hi_text, delta_text) = if let Some(delta_pos) = find_top_level_kw(rest, "delta") {
        (rest[..delta_pos].trim(), Some(rest[delta_pos + 5..].trim()))
    } else {
        (rest, None)
    };

    let min = parse_property_value_from_text(lo_text)?;
    let max = parse_property_value_from_text(hi_text)?;
    let delta = delta_text
        .and_then(parse_property_value_from_text)
        .map(Box::new);

    Some(PropertyExpr::Range {
        min: Box::new(min),
        max: Box::new(max),
        delta,
    })
}

/// Find the position of a substring at top level (not inside brackets/parens).
fn find_top_level(s: &str, needle: &str) -> Option<usize> {
    let mut depth = 0i32;
    let bytes = s.as_bytes();
    let needle_bytes = needle.as_bytes();
    if needle_bytes.len() > bytes.len() {
        return None;
    }
    for i in 0..=bytes.len() - needle_bytes.len() {
        match bytes[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && &bytes[i..i + needle_bytes.len()] == needle_bytes {
            return Some(i);
        }
    }
    None
}

/// Find a keyword at top level with word boundary checking.
fn find_top_level_kw(s: &str, kw: &str) -> Option<usize> {
    let mut depth = 0i32;
    let bytes = s.as_bytes();
    let kw_bytes = kw.as_bytes();
    if kw_bytes.len() > bytes.len() {
        return None;
    }
    for i in 0..=bytes.len() - kw_bytes.len() {
        match bytes[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            _ => {}
        }
        if depth == 0
            && bytes[i..].starts_with(kw_bytes)
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && (i + kw_bytes.len() >= bytes.len()
                || !bytes[i + kw_bytes.len()].is_ascii_alphanumeric())
        {
            return Some(i);
        }
    }
    None
}

/// Try to parse a numeric literal (integer or real) with optional unit.
fn try_parse_numeric_from_text(text: &str) -> Option<PropertyExpr> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Handle leading sign
    let (sign, rest) = if let Some(r) = text.strip_prefix('-') {
        (-1i64, r.trim_start())
    } else if let Some(r) = text.strip_prefix('+') {
        (1i64, r.trim_start())
    } else {
        (1i64, text)
    };

    // Split into number part and optional unit
    let mut parts = rest.splitn(2, |c: char| c.is_whitespace());
    let num_str = parts.next()?;
    let unit_str = parts.next().map(|s| s.trim()).filter(|s| !s.is_empty());

    // Try integer first
    if let Some(val) = parse_aadl_integer(num_str) {
        let unit = unit_str.map(Name::new);
        return Some(PropertyExpr::Integer(val * sign, unit));
    }

    // Try real — only if it starts with a digit (so identifiers like "Periodic"
    // are not confused with scientific notation).
    if num_str.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && (num_str.contains('.') || num_str.contains('E') || num_str.contains('e'))
    {
        // Extra guard: for scientific notation without a dot (e.g. "1E3"),
        // make sure the part before E/e is all digits/underscores.
        let is_real = num_str.contains('.')
            || num_str.find(['E', 'e']).is_some_and(|pos| {
                num_str[..pos]
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '_')
            });
        if is_real {
            let display = if sign < 0 {
                format!("-{}", num_str)
            } else {
                num_str.to_string()
            };
            let unit = unit_str.map(Name::new);
            return Some(PropertyExpr::Real(display, unit));
        }
    }

    None
}

/// Parse a classifier reference from text: `Pkg::Type`, `Type.Impl`, `Pkg::Type.Impl`, or `Type`
fn parse_classifier_ref_text(text: &str) -> Option<ClassifierRef> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Check for `Pkg::Type.Impl` or `Pkg::Type` or `Type.Impl` or `Type`
    if let Some(colon_pos) = text.rfind("::") {
        let pkg = &text[..colon_pos];
        let rest = &text[colon_pos + 2..];
        if let Some(dot_pos) = rest.find('.') {
            let type_name = &rest[..dot_pos];
            let impl_name = &rest[dot_pos + 1..];
            Some(ClassifierRef::implementation(
                Some(Name::new(pkg)),
                Name::new(type_name),
                Name::new(impl_name),
            ))
        } else {
            Some(ClassifierRef::qualified(Name::new(pkg), Name::new(rest)))
        }
    } else if let Some(dot_pos) = text.find('.') {
        let type_name = &text[..dot_pos];
        let impl_name = &text[dot_pos + 1..];
        Some(ClassifierRef::implementation(
            None,
            Name::new(type_name),
            Name::new(impl_name),
        ))
    } else {
        Some(ClassifierRef::type_only(Name::new(text)))
    }
}

#[cfg(test)]
mod lowering_diagnostic_tests {
    use super::*;
    use spar_syntax::parse;

    #[test]
    fn based_integer_underscore_separators_value(/* #339 */) {
        // `_` digit separators inside a based literal must be ignored and yield
        // the same value as the separator-free form (AADL v2.3). This guards the
        // value semantics; the lexer change is what makes the whole token reach
        // this path in the first place.
        assert_eq!(parse_aadl_integer("16#0800_0000#"), Some(134_217_728));
        assert_eq!(
            parse_aadl_integer("16#0800_0000#"),
            parse_aadl_integer("16#08000000#"),
            "separated and unseparated base-16 literals must be equal"
        );
        assert_eq!(parse_aadl_integer("2#1010_1010#"), Some(170));
        assert_eq!(parse_aadl_integer_or_real("16#0800_0000#"), 134_217_728);
    }

    // rivet: verifies REQ-HIR-NO-LOST-PARTS-001
    #[test]
    fn a_classifier_ref_splits_into_package_type_and_implementation() {
        for (written, package, type_name, impl_name) in [
            ("T", None, "T", None),
            ("T.i", None, "T", Some("i")),
            ("L::T", Some("L"), "T", None),
            ("L::S::T", Some("L::S"), "T", None),
            ("L :: S :: T . i", Some("L::S"), "T", Some("i")),
            // A parse error, but the type is still named.
            ("T.", None, "T", None),
        ] {
            let parsed = parse(&format!(
                "package P\npublic\n  system S\n  end S;\n  system implementation S.i\n    \
                 subcomponents\n      x : system {written};\n  end S.i;\nend P;\n"
            ));
            let node = parsed
                .syntax_node()
                .descendants()
                .find(|n| n.kind() == SyntaxKind::SUBCOMPONENT)
                .expect("subcomponent node");
            let expected = ClassifierRef {
                package: package.map(Name::new),
                type_name: Name::new(type_name),
                impl_name: impl_name.map(Name::new),
            };
            assert_eq!(
                extract_classifier_ref_from_child(&node),
                Some(expected),
                "{written}"
            );
        }
    }

    #[test]
    fn annex_library_emits_diagnostic() {
        let src = r#"
package Pkg
public
  annex EMV2 {**
    error model behavior
  **};
end Pkg;
"#;
        let parsed = parse(src);
        let tree = lower_file(&parsed.syntax_node());
        assert!(
            tree.diagnostics
                .iter()
                .any(|d| d.message.contains("annex") && d.severity == LoweringSeverity::Warning),
            "should emit warning diagnostic for unparsed annex: {:?}",
            tree.diagnostics
        );
    }

    #[test]
    fn known_syntax_kinds_no_spurious_warnings() {
        let src = r#"
package Pkg
public
  system S
  end S;
end Pkg;
"#;
        let parsed = parse(src);
        let tree = lower_file(&parsed.syntax_node());
        let unhandled: Vec<_> = tree
            .diagnostics
            .iter()
            .filter(|d| d.message.contains("unhandled"))
            .collect();
        assert!(
            unhandled.is_empty(),
            "known constructs should not produce unhandled warnings: {:?}",
            unhandled
        );
    }

    #[test]
    fn no_diagnostics_for_clean_package() {
        let src = r#"
package Clean
public
  system A
    features
      inp: in data port;
  end A;

  system implementation A.Impl
    subcomponents
      sub1: system B;
  end A.Impl;

  system B
  end B;
end Clean;
"#;
        let parsed = parse(src);
        let tree = lower_file(&parsed.syntax_node());
        assert!(
            tree.diagnostics.is_empty(),
            "clean package should produce no diagnostics: {:?}",
            tree.diagnostics
        );
    }

    #[test]
    fn requires_modes_flag_set_on_component_type() {
        let src = r#"
package Pkg
public
  system S
    requires modes
      fast : mode ;
      slow : initial mode ;
  end S;
end Pkg;
"#;
        let parsed = parse(src);
        let tree = lower_file(&parsed.syntax_node());
        let ct = &tree.component_types.iter().next().unwrap().1;
        assert!(
            ct.requires_modes,
            "component type with `requires modes` should set requires_modes = true"
        );
    }

    #[test]
    fn regular_modes_flag_not_set() {
        let src = r#"
package Pkg
public
  system S
    modes
      fast : mode ;
      slow : initial mode ;
  end S;
end Pkg;
"#;
        let parsed = parse(src);
        let tree = lower_file(&parsed.syntax_node());
        let ct = &tree.component_types.iter().next().unwrap().1;
        assert!(
            !ct.requires_modes,
            "component type with plain `modes` should have requires_modes = false"
        );
    }

    #[test]
    fn no_modes_section_flag_is_false() {
        let src = r#"
package Pkg
public
  system S
  end S;
end Pkg;
"#;
        let parsed = parse(src);
        let tree = lower_file(&parsed.syntax_node());
        let ct = &tree.component_types.iter().next().unwrap().1;
        assert!(
            !ct.requires_modes,
            "component type without modes section should have requires_modes = false"
        );
    }

    #[test]
    fn requires_modes_on_component_impl() {
        let src = r#"
package Pkg
public
  system S
  end S;

  system implementation S.Impl
    requires modes
      active : mode ;
  end S.Impl;
end Pkg;
"#;
        let parsed = parse(src);
        let tree = lower_file(&parsed.syntax_node());
        let ci = &tree.component_impls.iter().next().unwrap().1;
        assert!(
            ci.requires_modes,
            "component impl with `requires modes` should set requires_modes = true"
        );
    }
}

#[cfg(test)]
mod range_lowering_tests {
    use super::*;
    use spar_syntax::{SyntaxKind, parse};

    /// Regression for the `unwrap_or(0)` silent-substitution bug in
    /// `lower_range_from_tokens`. An AADL range whose min literal
    /// exceeds i64 must NOT lower to `Integer(0, _)` — a forged bound
    /// that downstream analyses would consume as legitimate.
    #[test]
    fn overflowing_range_min_does_not_silently_become_zero() {
        // -9999999999999999999 is magnitude ~1e19, well above i64::MAX.
        let src = r#"
package P
public
  processor Proc
    properties
      Compute_Execution_Time => -9999999999999999999 ms .. 10 ms;
  end Proc;
end P;
"#;
        let parsed = parse(src);
        // Walk to the RANGE_VALUE node and lower it directly.
        let range = parsed
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::RANGE_VALUE)
            .expect("range value node");
        // Since #546 a range minimum is its own value node, so a parsed
        // range lowers through `lower_range_value`.
        let lowered = lower_range_value(&range).expect("range lowers");
        match lowered {
            PropertyExpr::Range { min, .. } => match *min {
                PropertyExpr::Integer(0, _) => {
                    panic!(
                        "range min silently became 0 on i64 overflow; \
                         author wrote -9999999999999999999"
                    );
                }
                PropertyExpr::Integer(_, _) => {
                    // Unexpected: should not fit in i64. A non-zero i64
                    // would mean saturation or wrap — also wrong, but
                    // not the regression we're guarding against here.
                    panic!("range min fit in i64 unexpectedly");
                }
                PropertyExpr::Opaque(text) => {
                    assert!(
                        text.contains("9999999999999999999"),
                        "Opaque min must preserve the original literal; got {text:?}"
                    );
                }
                other => panic!("unexpected min shape: {other:?}"),
            },
            other => panic!("expected Range, got {other:?}"),
        }
    }

    /// In-range positive integer range-min still lowers correctly.
    #[test]
    fn in_range_positive_min_lowers_correctly() {
        let src = r#"
package P
public
  processor Proc
    properties
      Compute_Execution_Time => 5 ms .. 10 ms;
  end Proc;
end P;
"#;
        let parsed = parse(src);
        let range = parsed
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::RANGE_VALUE)
            .expect("range value node");
        // Since #546 a range minimum is its own value node, so a parsed
        // range lowers through `lower_range_value`.
        let lowered = lower_range_value(&range).expect("range lowers");
        match lowered {
            PropertyExpr::Range { min, .. } => match *min {
                PropertyExpr::Integer(5, _) => {}
                other => panic!("expected Integer(5, _), got {other:?}"),
            },
            other => panic!("expected Range, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod text_fallback_tests {
    use super::*;

    #[test]
    fn record_simple_fields() {
        let expr = parse_property_value_from_text("[x => 1; y => 2;]").unwrap();
        match expr {
            PropertyExpr::Record(fields) => {
                assert_eq!(fields.len(), 2);
                assert_eq!(fields[0].0.as_str(), "x");
                assert_eq!(fields[0].1, PropertyExpr::Integer(1, None));
                assert_eq!(fields[1].0.as_str(), "y");
                assert_eq!(fields[1].1, PropertyExpr::Integer(2, None));
            }
            other => panic!("expected Record, got {:?}", other),
        }
    }

    #[test]
    fn record_with_enum_fields() {
        let expr = parse_property_value_from_text(
            "[Data_Representation => Integer; Base_Type => classifier (Base_Types::Integer);]",
        )
        .unwrap();
        match expr {
            PropertyExpr::Record(fields) => {
                assert_eq!(fields.len(), 2);
                assert_eq!(fields[0].0.as_str(), "Data_Representation");
                assert_eq!(fields[0].1, PropertyExpr::Enum(Name::new("Integer")));
                assert_eq!(fields[1].0.as_str(), "Base_Type");
                match &fields[1].1 {
                    PropertyExpr::ClassifierValue(cr) => {
                        assert_eq!(cr.type_name.as_str(), "Integer");
                        assert_eq!(cr.package.as_ref().unwrap().as_str(), "Base_Types");
                    }
                    other => panic!("expected ClassifierValue, got {:?}", other),
                }
            }
            other => panic!("expected Record, got {:?}", other),
        }
    }

    #[test]
    fn nested_list() {
        let expr = parse_property_value_from_text("((1, 2), (3, 4))").unwrap();
        match expr {
            PropertyExpr::List(items) => {
                assert_eq!(items.len(), 2);
                match &items[0] {
                    PropertyExpr::List(inner) => {
                        assert_eq!(inner.len(), 2);
                        assert_eq!(inner[0], PropertyExpr::Integer(1, None));
                        assert_eq!(inner[1], PropertyExpr::Integer(2, None));
                    }
                    other => panic!("expected inner List, got {:?}", other),
                }
                match &items[1] {
                    PropertyExpr::List(inner) => {
                        assert_eq!(inner.len(), 2);
                        assert_eq!(inner[0], PropertyExpr::Integer(3, None));
                        assert_eq!(inner[1], PropertyExpr::Integer(4, None));
                    }
                    other => panic!("expected inner List, got {:?}", other),
                }
            }
            other => panic!("expected List, got {:?}", other),
        }
    }

    #[test]
    fn list_of_records() {
        let expr = parse_property_value_from_text("([a => 1;], [a => 2;])").unwrap();
        match expr {
            PropertyExpr::List(items) => {
                assert_eq!(items.len(), 2);
                match &items[0] {
                    PropertyExpr::Record(fields) => {
                        assert_eq!(fields.len(), 1);
                        assert_eq!(fields[0].0.as_str(), "a");
                        assert_eq!(fields[0].1, PropertyExpr::Integer(1, None));
                    }
                    other => panic!("expected Record, got {:?}", other),
                }
                match &items[1] {
                    PropertyExpr::Record(fields) => {
                        assert_eq!(fields.len(), 1);
                        assert_eq!(fields[0].0.as_str(), "a");
                        assert_eq!(fields[0].1, PropertyExpr::Integer(2, None));
                    }
                    other => panic!("expected Record, got {:?}", other),
                }
            }
            other => panic!("expected List, got {:?}", other),
        }
    }

    #[test]
    fn empty_record() {
        let expr = parse_property_value_from_text("[]").unwrap();
        assert_eq!(expr, PropertyExpr::Record(Vec::new()));
    }

    #[test]
    fn empty_list() {
        let expr = parse_property_value_from_text("()").unwrap();
        assert_eq!(expr, PropertyExpr::List(Vec::new()));
    }

    #[test]
    fn integer_with_unit() {
        let expr = parse_property_value_from_text("10 ms").unwrap();
        assert_eq!(expr, PropertyExpr::Integer(10, Some(Name::new("ms"))));
    }

    #[test]
    fn boolean_value() {
        assert_eq!(
            parse_property_value_from_text("true").unwrap(),
            PropertyExpr::Boolean(true)
        );
        assert_eq!(
            parse_property_value_from_text("false").unwrap(),
            PropertyExpr::Boolean(false)
        );
    }

    #[test]
    fn classifier_value() {
        let expr = parse_property_value_from_text("classifier (Pkg::Type)").unwrap();
        match expr {
            PropertyExpr::ClassifierValue(cr) => {
                assert_eq!(cr.package.as_ref().unwrap().as_str(), "Pkg");
                assert_eq!(cr.type_name.as_str(), "Type");
            }
            other => panic!("expected ClassifierValue, got {:?}", other),
        }
    }

    #[test]
    fn reference_value() {
        let expr = parse_property_value_from_text("reference (cpu1)").unwrap();
        assert_eq!(expr, PropertyExpr::ReferenceValue("cpu1".to_string()));
    }

    #[test]
    fn string_literal() {
        let expr = parse_property_value_from_text(r#""hello world""#).unwrap();
        assert_eq!(expr, PropertyExpr::StringLit("hello world".to_string()));
    }

    #[test]
    fn range_value() {
        let expr = parse_property_value_from_text("1 .. 100").unwrap();
        match expr {
            PropertyExpr::Range { min, max, delta } => {
                assert_eq!(*min, PropertyExpr::Integer(1, None));
                assert_eq!(*max, PropertyExpr::Integer(100, None));
                assert!(delta.is_none());
            }
            other => panic!("expected Range, got {:?}", other),
        }
    }

    #[test]
    fn enum_value() {
        let expr = parse_property_value_from_text("Periodic").unwrap();
        assert_eq!(expr, PropertyExpr::Enum(Name::new("Periodic")));
    }

    #[test]
    fn value_ref() {
        let expr = parse_property_value_from_text("value(Other_Prop)").unwrap();
        assert_eq!(expr, PropertyExpr::ValueRef(Name::new("Other_Prop")));
    }

    #[test]
    fn negative_integer() {
        let expr = parse_property_value_from_text("-42").unwrap();
        assert_eq!(expr, PropertyExpr::Integer(-42, None));
    }

    #[test]
    fn real_with_unit() {
        let expr = parse_property_value_from_text("3.14 Hz").unwrap();
        assert_eq!(
            expr,
            PropertyExpr::Real("3.14".to_string(), Some(Name::new("Hz")))
        );
    }

    #[test]
    fn record_with_nested_record() {
        let expr = parse_property_value_from_text("[outer => [inner => 42;];]").unwrap();
        match expr {
            PropertyExpr::Record(fields) => {
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].0.as_str(), "outer");
                match &fields[0].1 {
                    PropertyExpr::Record(inner) => {
                        assert_eq!(inner.len(), 1);
                        assert_eq!(inner[0].0.as_str(), "inner");
                        assert_eq!(inner[0].1, PropertyExpr::Integer(42, None));
                    }
                    other => panic!("expected inner Record, got {:?}", other),
                }
            }
            other => panic!("expected Record, got {:?}", other),
        }
    }

    #[test]
    fn flat_list_of_integers() {
        let expr = parse_property_value_from_text("(10, 20, 30)").unwrap();
        match expr {
            PropertyExpr::List(items) => {
                assert_eq!(items.len(), 3);
                assert_eq!(items[0], PropertyExpr::Integer(10, None));
                assert_eq!(items[1], PropertyExpr::Integer(20, None));
                assert_eq!(items[2], PropertyExpr::Integer(30, None));
            }
            other => panic!("expected List, got {:?}", other),
        }
    }

    #[test]
    fn record_trailing_no_semicolon() {
        // Records where the last field omits the trailing semicolon
        let expr = parse_property_value_from_text("[x => 1; y => 2]").unwrap();
        match expr {
            PropertyExpr::Record(fields) => {
                assert_eq!(fields.len(), 2);
                assert_eq!(fields[0].0.as_str(), "x");
                assert_eq!(fields[1].0.as_str(), "y");
            }
            other => panic!("expected Record, got {:?}", other),
        }
    }

    /// Regression for #235 (second report): AADL is case-insensitive
    /// (AS5506 §15), and the lexer's keyword lookup lowercases — but
    /// `parse_category`/`extract_direction` matched raw CST text, so
    /// `SYSTEM IMPLEMENTATION` lowered to NOTHING: every declaration was
    /// silently dropped from the item tree and `spar instance` returned
    /// an empty model.
    #[test]
    fn parse_category_and_direction_are_case_insensitive() {
        assert_eq!(parse_category("SYSTEM"), Some(ComponentCategory::System));
        assert_eq!(parse_category("Thread"), Some(ComponentCategory::Thread));
        assert_eq!(
            parse_category("THREAD   GROUP"),
            Some(ComponentCategory::ThreadGroup)
        );
        assert_eq!(
            parse_category("Virtual PROCESSOR"),
            Some(ComponentCategory::VirtualProcessor)
        );
        assert_eq!(parse_category("not_a_category"), None);
    }

    /// End-to-end: an all-uppercase-keyword package must lower to the same
    /// item-tree shape as its lowercase twin (the #235 instantiation repro).
    /// Ignored under Miri: parses via rowan (upstream rowan#192 UB).
    #[test]
    #[cfg_attr(miri, ignore = "parses via rowan — upstream rowan#192 UB under Miri")]
    fn uppercase_keywords_lower_to_full_item_tree() {
        let src = r#"
PACKAGE up_pkg
PUBLIC

THREAD T
  FEATURES
    din: IN DATA PORT;
END T;

THREAD IMPLEMENTATION T.Impl
END T.Impl;

SYSTEM Top
END Top;

SYSTEM IMPLEMENTATION Top.Impl
SUBCOMPONENTS
  t1: THREAD T.Impl;
END Top.Impl;

END up_pkg;
"#;
        let db = crate::HirDefDatabase::default();
        let sf = spar_base_db::SourceFile::new(&db, "u.aadl".to_string(), src.to_string());
        let tree = crate::file_item_tree(&db, sf);

        assert_eq!(
            tree.component_types.iter().count(),
            2,
            "both component types must survive lowering"
        );
        assert_eq!(
            tree.component_impls.iter().count(),
            2,
            "both implementations must survive lowering"
        );
        let top_impl = tree
            .component_impls
            .iter()
            .find(|(_, i)| i.type_name.as_str() == "Top")
            .map(|(_, i)| i)
            .expect("Top.Impl lowered");
        assert_eq!(top_impl.category, ComponentCategory::System);
        assert_eq!(top_impl.subcomponents.len(), 1, "subcomponent retained");
        // Direction extraction must also be case-insensitive (`IN DATA PORT`).
        let t = tree
            .component_types
            .iter()
            .find(|(_, c)| c.name.as_str() == "T")
            .map(|(_, c)| c)
            .expect("T lowered");
        let feat_idx = *t.features.first().expect("feature lowered");
        assert_eq!(tree.features[feat_idx].direction, Some(Direction::In));
    }
}

#[cfg(test)]
mod modal_value_lowering_tests {
    use super::*;
    use spar_syntax::{SyntaxKind, parse};

    fn lower_assoc(props: &str) -> PropertyAssociationItem {
        let src = format!(
            "package P\npublic\n  thread T\n    properties\n      {props}\n  end T;\nend P;\n"
        );
        let parsed = parse(&src);
        let node = parsed
            .syntax_node()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::PROPERTY_ASSOCIATION)
            .expect("property association node");
        lower_single_property_association(&node).expect("association lowers")
    }

    fn modes(v: &ModalPropertyValueItem) -> Vec<&str> {
        v.in_modes.iter().map(Name::as_str).collect()
    }

    // rivet: verifies REQ-AADL-PROPERTY-DUPLICATE-001
    #[test]
    fn in_binding_lowers_to_its_classifier() {
        let pa = lower_assoc("Stack_Size => 2 KByte in binding ( p . FAST );");
        assert_eq!(pa.in_binding.as_deref(), Some("p.FAST"));
        assert_eq!(pa.value, "2 KByte");
        assert!(lower_assoc("Stack_Size => 2 KByte;").in_binding.is_none());
    }

    // rivet: verifies REQ-AADL-MODAL-PROPERTY-VALUES-001
    #[test]
    fn every_modal_value_keeps_its_modes() {
        let pa = lower_assoc(
            "Period => 10 ms in modes (fast, boost), 5 * 8 ms in modes (slow), 25 ms applies to t;",
        );
        // The non-modal reading is unchanged: the first value and its modes.
        assert_eq!(pa.value, "10 ms");
        assert_eq!(pa.in_modes, vec![Name::new("fast"), Name::new("boost")]);
        assert_eq!(pa.applies_to.as_deref(), Some("t"));

        let mv = &pa.modal_values;
        assert_eq!(mv.len(), 3, "{mv:#?}");
        assert_eq!(mv[0].value, "10 ms");
        assert_eq!(modes(&mv[0]), ["fast", "boost"]);
        assert!(matches!(
            mv[0].typed_value,
            Some(PropertyExpr::Integer(10, _))
        ));
        // A binary expression is one value, not two.
        assert_eq!(mv[1].value, "5 * 8 ms");
        assert_eq!(modes(&mv[1]), ["slow"]);
        assert!(mv[1].typed_value.is_some());
        // The value with no `in modes`; the `applies to` is not part of it.
        assert_eq!(mv[2].value, "25 ms");
        assert!(mv[2].in_modes.is_empty());
        assert!(matches!(
            mv[2].typed_value,
            Some(PropertyExpr::Integer(25, _))
        ));
    }

    // rivet: verifies REQ-AADL-MODAL-PROPERTY-VALUES-001
    #[test]
    fn a_modal_value_lowers_as_the_same_value_alone() {
        // Each value, written modally, must get the typed value the same text
        // gets as a plain association's first value.
        for value in [
            "5 * 8 ms",
            "reference (cpu)",
            "(reference (cpu))",
            "classifier (P::T)",
            "[x => 1; y => 2;]",
            "0.5 ms .. 2.0 ms",
            "Periodic",
            "\"s\"",
            "true",
            "-3",
        ] {
            let alone = lower_assoc(&format!("X => {value};"));
            let modal = lower_assoc(&format!("X => {value} in modes (m), {value};"));
            assert_eq!(modal.modal_values.len(), 2, "{value}");
            for mv in &modal.modal_values {
                assert_eq!(mv.value, alone.value, "{value}");
                assert_eq!(mv.typed_value, alone.typed_value, "{value}");
            }
        }
    }

    // rivet: verifies REQ-AADL-MODAL-PROPERTY-VALUES-001
    #[test]
    fn constant_and_append_arrows_are_not_part_of_a_value() {
        for props in [
            "X => constant 10 ms in modes (m), 20 ms;",
            "X +=> 10 ms in modes (m), 20 ms;",
        ] {
            let pa = lower_assoc(props);
            let values: Vec<&str> = pa.modal_values.iter().map(|v| v.value.as_str()).collect();
            assert_eq!(values, ["10 ms", "20 ms"], "{props}");
            assert_eq!(pa.value, "10 ms", "{props}");
        }
    }

    // rivet: verifies REQ-AADL-MODAL-PROPERTY-VALUES-001
    #[test]
    fn a_non_modal_association_records_no_modal_values() {
        // No value is modal — and a list value's commas are inside the
        // LIST_VALUE — so nothing beyond `value` / `typed_value`.
        let pa = lower_assoc("Period => 10 ms;");
        assert!(pa.modal_values.is_empty());
        let pa = lower_assoc("Source_Text => (\"a.c\", \"b.c\");");
        assert!(pa.modal_values.is_empty());
    }

    // rivet: verifies REQ-AADL-MODAL-PROPERTY-VALUES-001
    #[test]
    fn a_list_value_in_a_modal_association_is_one_value() {
        let pa = lower_assoc("Source_Text => (\"a.c\", \"b.c\") in modes (m), (\"c.c\");");
        let mv = &pa.modal_values;
        assert_eq!(mv.len(), 2, "{mv:#?}");
        assert!(matches!(&mv[0].typed_value, Some(PropertyExpr::List(l)) if l.len() == 2));
        assert_eq!(modes(&mv[0]), ["m"]);
        assert!(matches!(&mv[1].typed_value, Some(PropertyExpr::List(l)) if l.len() == 1));
        assert!(mv[1].in_modes.is_empty());
    }
}
