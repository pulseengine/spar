//! The names of classifiers in the declarations an instance is built from
//! (REQ-HIR-NAMES-RESOLVE-OR-FAIL-001).
//!
//! Every declaration is checked once, here. A name that does not lead to
//! exactly one known classifier of a fitting kind is an error of the instance:
//! what it stands for is missing from the model, so no result about the model
//! can be right.

use super::{Builder, InstanceDiagnostic};
use crate::item_tree::{
    ComponentCategory, ComponentImplItem, FeatureIdx, FeatureKind, PrototypeIdx,
};
use crate::name::{ClassifierRef, Name};
use crate::resolver::{ItemLoc, ResolvedClassifier};

/// Two kinds of declaration can have the same [`ItemLoc`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Declaration {
    Type,
    Implementation,
    FeatureGroupType,
}

/// Add `value`, or replace the one that has the name already.
pub(super) fn put_by_name<T>(all: &mut Vec<(Name, T)>, name: Name, value: T) {
    match all.iter_mut().find(|(n, _)| n.eq_ci(&name)) {
        Some(earlier) => *earlier = (name, value),
        None => all.push((name, value)),
    }
}

/// Whether a component or feature of category `wanted` can have a classifier
/// of category `found`. An abstract one stands for any.
fn fits(wanted: ComponentCategory, found: ComponentCategory) -> bool {
    use ComponentCategory::Abstract;
    wanted == found || wanted == Abstract || found == Abstract
}

/// The categories a classifier of a feature can have; empty for any.
fn categories_of(kind: FeatureKind) -> &'static [ComponentCategory] {
    use ComponentCategory as C;
    match kind {
        FeatureKind::DataPort
        | FeatureKind::EventPort
        | FeatureKind::EventDataPort
        | FeatureKind::Parameter
        | FeatureKind::DataAccess => &[C::Data],
        FeatureKind::BusAccess => &[C::Bus, C::VirtualBus],
        FeatureKind::SubprogramAccess => &[C::Subprogram],
        FeatureKind::SubprogramGroupAccess => &[C::SubprogramGroup],
        FeatureKind::FeatureGroup | FeatureKind::AbstractFeature => &[],
    }
}

impl Builder<'_> {
    /// The type at `loc` and the types it extends, oldest first, each with its
    /// package. It ends before a type that is already in it.
    pub(super) fn type_chain(&self, loc: ItemLoc, package: &Name) -> Vec<(ItemLoc, Name)> {
        self.chain(loc, package, |loc, package| {
            let parent = self.scope.get_component_type(loc)?.extends.as_ref()?;
            match self.scope.resolve_classifier(package, parent) {
                ResolvedClassifier::ComponentType { loc, package } => Some((loc, package)),
                _ => None,
            }
        })
    }

    /// Like [`Self::type_chain`], for an implementation.
    pub(super) fn impl_chain(&self, loc: ItemLoc, package: &Name) -> Vec<(ItemLoc, Name)> {
        self.chain(loc, package, |loc, package| {
            let parent = self.scope.get_component_impl(loc)?.extends.as_ref()?;
            match self.scope.resolve_classifier(package, parent) {
                ResolvedClassifier::ComponentImpl { loc, package } => Some((loc, package)),
                _ => None,
            }
        })
    }

    fn chain(
        &self,
        loc: ItemLoc,
        package: &Name,
        parent: impl Fn(ItemLoc, &Name) -> Option<(ItemLoc, Name)>,
    ) -> Vec<(ItemLoc, Name)> {
        let mut chain = vec![(loc, package.clone())];
        while let Some((loc, package)) = chain.last().and_then(|(loc, pkg)| parent(*loc, pkg)) {
            if chain.iter().any(|(earlier, _)| *earlier == loc) {
                break;
            }
            chain.push((loc, package));
        }
        chain.reverse();
        chain
    }

    /// The type name and the package a classifier is declared with.
    pub(super) fn declared_name(&self, resolved: &ResolvedClassifier) -> Option<(Name, Name)> {
        let (name, package) = match resolved {
            ResolvedClassifier::ComponentType { loc, package } => {
                (&self.scope.get_component_type(*loc)?.name, package)
            }
            ResolvedClassifier::ComponentImpl { loc, package } => {
                (&self.scope.get_component_impl(*loc)?.type_name, package)
            }
            ResolvedClassifier::FeatureGroupType { loc, package } => {
                (&self.scope.get_feature_group_type(*loc)?.name, package)
            }
            _ => return None,
        };
        Some((name.clone(), package.clone()))
    }

    fn name_error(&mut self, path: Vec<Name>, message: String) {
        self.diagnostics.push(InstanceDiagnostic {
            message,
            path,
            not_checked: false,
        });
    }

    /// Check the names a component type is declared with.
    pub(super) fn check_type_names(&mut self, loc: ItemLoc, package: &Name) {
        if !self.names_checked.insert((Declaration::Type, loc)) {
            return;
        }
        let scope = self.scope;
        let Some(ct) = scope.get_component_type(loc) else {
            return;
        };
        let holder = Name::new(&format!("{package}::{}", ct.name));
        if let Some(parent) = &ct.extends {
            let problem = scope.name_problem(package, parent).or_else(|| {
                let found = scope.resolve_classifier(package, parent);
                let is_type = matches!(found, ResolvedClassifier::ComponentType { .. });
                (!is_type).then(|| format!("'{parent}' is no component type"))
            });
            if let Some(problem) = problem {
                let message = format!("what '{holder}' extends is missing: {problem}");
                self.name_error(vec![holder.clone()], message);
            }
        }
        let prototypes = self.prototypes_of_type(loc, package);
        self.check_feature_names(&holder, package, loc.tree, &ct.features, &prototypes);
    }

    /// Check the names a component implementation is declared with. One that
    /// does not resolve in `sub : <category> Type.impl` is reported where the
    /// subcomponent is built.
    pub(super) fn check_impl_names(&mut self, loc: ItemLoc, package: &Name) {
        if !self
            .names_checked
            .insert((Declaration::Implementation, loc))
        {
            return;
        }
        let scope = self.scope;
        let (Some(ci), Some(tree)) = (scope.get_component_impl(loc), scope.tree(loc.tree)) else {
            return;
        };
        let holder = Name::new(&format!("{package}::{}.{}", ci.type_name, ci.impl_name));
        let of_type = ClassifierRef::qualified(package.clone(), ci.type_name.clone());
        if let Some(problem) = scope.name_problem(package, &of_type) {
            let message = format!("the type of '{holder}' is missing: {problem}");
            self.name_error(vec![holder.clone()], message);
        }
        if let Some(parent) = &ci.extends {
            let problem = scope.name_problem(package, parent).or_else(|| {
                let found = scope.resolve_classifier(package, parent);
                let is_impl = matches!(found, ResolvedClassifier::ComponentImpl { .. });
                (!is_impl).then(|| format!("'{parent}' is no component implementation"))
            });
            if let Some(problem) = problem {
                let message = format!("what '{holder}' extends is missing: {problem}");
                self.name_error(vec![holder.clone()], message);
            }
        }

        let prototypes = self.prototypes_of_impl(ci, loc, package);
        for &sub in &ci.subcomponents {
            let sub = &tree.subcomponents[sub];
            let Some(classifier) = &sub.classifier else {
                continue;
            };
            let resolved = scope.resolve_classifier(package, classifier);
            let category = match &resolved {
                ResolvedClassifier::ComponentType { loc, .. } => {
                    scope.get_component_type(*loc).map(|t| t.category)
                }
                ResolvedClassifier::ComponentImpl { loc, .. } => {
                    scope.get_component_impl(*loc).map(|i| i.category)
                }
                _ => None,
            };
            let name = &sub.name;
            let problem = if is_prototype(classifier, &prototypes) {
                format!(
                    "'{name}' is a '{classifier}', which is a prototype, so it was built without \
                     what it stands for; name that classifier instead"
                )
            } else if let Some(problem) = scope.name_problem(package, classifier) {
                if classifier.impl_name.is_some() && category.is_none() {
                    continue;
                }
                format!("the type of '{name}' is missing: {problem}")
            } else {
                match category {
                    Some(found) if fits(sub.category, found) => continue,
                    Some(found) => {
                        format!(
                            "'{name}' is a {}, but '{classifier}' is a {found}",
                            sub.category
                        )
                    }
                    None => format!("'{name}' is a '{classifier}', which is no component type"),
                }
            };
            self.name_error(vec![holder.clone(), name.clone()], problem);
        }
    }

    /// Check the names a feature group type is declared with.
    fn check_group_names(&mut self, loc: ItemLoc, package: &Name) {
        let declaration = (Declaration::FeatureGroupType, loc);
        if !self.names_checked.insert(declaration) {
            return;
        }
        let scope = self.scope;
        let Some(group) = scope.get_feature_group_type(loc) else {
            return;
        };
        let holder = Name::new(&format!("{package}::{}", group.name));
        for (parent, how) in [
            (&group.extends, "extends"),
            (&group.inverse_of, "is the inverse of"),
        ] {
            let Some(parent) = parent else { continue };
            match self.group_named(package, parent) {
                Ok((loc, package)) => self.check_group_names(loc, &package),
                Err(problem) => {
                    let message = format!("what '{holder}' {how} is missing: {problem}");
                    self.name_error(vec![holder.clone()], message);
                }
            }
        }
        let prototypes = self.names_of(loc.tree, &group.prototypes);
        self.check_feature_names(&holder, package, loc.tree, &group.features, &prototypes);
    }

    fn group_named(
        &self,
        package: &Name,
        reference: &ClassifierRef,
    ) -> Result<(ItemLoc, Name), String> {
        if let Some(problem) = self.scope.name_problem(package, reference) {
            return Err(problem);
        }
        match self.scope.resolve_classifier(package, reference) {
            ResolvedClassifier::FeatureGroupType { loc, package } => Ok((loc, package)),
            _ => Err(format!("'{reference}' is no feature group type")),
        }
    }

    fn check_feature_names(
        &mut self,
        holder: &Name,
        package: &Name,
        tree: usize,
        features: &[FeatureIdx],
        prototypes: &[Name],
    ) {
        let scope = self.scope;
        for &feature in features {
            let Some(feature) = scope.get_feature(tree, feature) else {
                continue;
            };
            let Some(classifier) = &feature.classifier else {
                continue;
            };
            let path = vec![holder.clone(), feature.name.clone()];
            let name = &feature.name;
            if is_prototype(classifier, prototypes) {
                self.diagnostics.push(InstanceDiagnostic {
                    message: format!(
                        "spar did not check the type of feature '{name}': '{classifier}' is a \
                         prototype"
                    ),
                    path,
                    not_checked: true,
                });
                continue;
            }
            let problem = if feature.kind == FeatureKind::FeatureGroup {
                match self.group_named(package, classifier) {
                    Ok((loc, package)) => {
                        self.check_group_names(loc, &package);
                        continue;
                    }
                    Err(problem) => problem,
                }
            } else if let Some(problem) = scope.name_problem(package, classifier) {
                problem
            } else {
                let category = match scope.resolve_classifier(package, classifier) {
                    ResolvedClassifier::ComponentType { loc, .. } => {
                        scope.get_component_type(loc).map(|t| t.category)
                    }
                    ResolvedClassifier::ComponentImpl { loc, .. } => {
                        scope.get_component_impl(loc).map(|i| i.category)
                    }
                    _ => None,
                };
                let wanted = categories_of(feature.kind);
                let is_right = |found| wanted.iter().any(|&w| fits(w, found));
                if wanted.is_empty() || category.is_some_and(is_right) {
                    continue;
                }
                format!("'{classifier}' is no {}", wanted[0])
            };
            let message = format!("the type of feature '{name}' is missing: {problem}");
            self.name_error(path, message);
        }
    }

    fn names_of(&self, tree: usize, prototypes: &[PrototypeIdx]) -> Vec<Name> {
        let tree = self.scope.tree(tree);
        let names = tree.map(|tree| prototypes.iter().map(|&p| tree.prototypes[p].name.clone()));
        names.into_iter().flatten().collect()
    }

    fn prototypes_of_type(&self, loc: ItemLoc, package: &Name) -> Vec<Name> {
        let mut names = Vec::new();
        for (loc, _) in self.type_chain(loc, package) {
            if let Some(ct) = self.scope.get_component_type(loc) {
                names.extend(self.names_of(loc.tree, &ct.prototypes));
            }
        }
        names
    }

    /// Those of the implementation, of the ones it extends, and of its type.
    fn prototypes_of_impl(
        &self,
        ci: &ComponentImplItem,
        loc: ItemLoc,
        package: &Name,
    ) -> Vec<Name> {
        let mut names = Vec::new();
        for (loc, _) in self.impl_chain(loc, package) {
            if let Some(ci) = self.scope.get_component_impl(loc) {
                names.extend(self.names_of(loc.tree, &ci.prototypes));
            }
        }
        let of_type = ClassifierRef::qualified(package.clone(), ci.type_name.clone());
        if let ResolvedClassifier::ComponentType { loc, package } =
            self.scope.resolve_classifier(package, &of_type)
        {
            names.extend(self.prototypes_of_type(loc, &package));
        }
        names
    }
}

fn is_prototype(classifier: &ClassifierRef, prototypes: &[Name]) -> bool {
    classifier.package.is_none()
        && classifier.impl_name.is_none()
        && prototypes.iter().any(|p| p.eq_ci(&classifier.type_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::SystemInstance;
    use crate::resolver::GlobalScope;

    /// `M::S.i` of `src`.
    fn instance(src: &str) -> SystemInstance {
        let db = crate::HirDefDatabase::default();
        let file = spar_base_db::SourceFile::new(&db, "names.aadl".to_string(), src.to_string());
        let scope = GlobalScope::from_trees(vec![crate::file_item_tree(&db, file)]);
        SystemInstance::instantiate(&scope, &Name::new("M"), &Name::new("S"), &Name::new("i"))
    }

    // rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
    #[test]
    #[cfg_attr(miri, ignore = "parses via rowan — upstream rowan#192 UB under Miri")]
    fn a_classifier_fits_its_category_or_an_abstract_one() {
        for (part, port, problem) in [
            ("thread T", "D", None),
            ("thread T", "D.i", None),
            // An abstract one stands for any, on both sides.
            ("thread A", "D", None),
            ("abstract T", "D", None),
            ("thread T", "A", None),
            (
                "process T",
                "D",
                Some("'x' is a process, but 'T' is a thread"),
            ),
            (
                "thread T",
                "T",
                Some("the type of feature 'p' is missing: 'T' is no data"),
            ),
        ] {
            let inst = instance(&format!(
                "package M
public
  abstract A
  end A;
  data D
  end D;
  data implementation D.i
  end D.i;
  thread T
  end T;
  device Z
    features
      p : out data port {port};
  end Z;
  system S
  end S;
  system implementation S.i
    subcomponents
      x : {part};
      z : device Z;
  end S.i;
end M;
"
            ));
            let found: Vec<&str> = inst.diagnostics.iter().map(|d| &*d.message).collect();
            assert_eq!(found, Vec::from_iter(problem), "{part}, {port}");
        }
    }

    // rivet: verifies REQ-HIR-NAMES-RESOLVE-OR-FAIL-001
    #[test]
    #[cfg_attr(miri, ignore = "parses via rowan — upstream rowan#192 UB under Miri")]
    fn an_inherited_feature_group_keeps_the_package_of_its_type() {
        let inst = instance(
            "package L
public
  feature group F
    features
      f : in data port;
  end F;
  device A
    features
      g : feature group F;
  end A;
end L;

package M
public
  with L;
  device B extends L::A
  end B;
  system S
  end S;
  system implementation S.i
    subcomponents
      b : device B;
  end S.i;
end M;
",
        );
        let (_, group) = inst.features.iter().next().expect("the group");
        let of_l = ClassifierRef::qualified(Name::new("L"), Name::new("F"));
        assert_eq!(group.classifier, Some(of_l));
        assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    }
}
