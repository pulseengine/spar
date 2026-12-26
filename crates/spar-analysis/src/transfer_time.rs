//! `Communication_Properties::Transmission_Time`: how long data takes on a bus.
//!
//! AADL declares it as a record of two time ranges, `Fixed` for each transfer
//! and `PerByte` for each byte of it (AS5506 `Communication_Properties`). spar
//! also reads a single time, or a range, as the whole transfer.
//! REQ-ANALYSIS-TRANSFER-TIME-001.

use spar_hir_def::instance::{ComponentInstanceIdx, ConnectionInstanceIdx, SystemInstance};
use spar_hir_def::item_tree::{ConnectionKind, FeatureKind, PropertyExpr};
use spar_hir_def::properties::PropertyMap;

use crate::property_accessors::{extract_time_ps, extract_time_range_ps};

/// The fields of the record.
pub(crate) const FIXED: &str = "Fixed";
pub(crate) const PER_BYTE: &str = "PerByte";

/// The longest transfer, in picoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TransferTime {
    pub fixed_ps: u64,
    pub per_byte_ps: u64,
}

impl TransferTime {
    pub(crate) fn of(props: &PropertyMap) -> Option<Self> {
        const NAME: &str = "Transmission_Time";
        let expr = ["Communication_Properties", "Timing_Properties", ""]
            .iter()
            .find_map(|set| props.get_typed(set, NAME))?;
        Self::read(expr)
    }

    fn read(expr: &PropertyExpr) -> Option<Self> {
        let longest = |e: &PropertyExpr| {
            extract_time_range_ps(e)
                .map(|(_, max)| max)
                .or_else(|| extract_time_ps(e))
        };
        let PropertyExpr::Record(fields) = expr else {
            return Some(Self {
                fixed_ps: longest(expr)?,
                per_byte_ps: 0,
            });
        };
        let field = |name: &str| {
            let mut fields = fields.iter();
            let (_, value) = fields.find(|(n, _)| n.as_str().eq_ignore_ascii_case(name))?;
            longest(value)
        };
        Some(Self {
            fixed_ps: field(FIXED)?,
            per_byte_ps: field(PER_BYTE)?,
        })
    }

    /// The time for `bytes`, and whether that is all of it.
    pub(crate) fn for_bytes(self, bytes: Option<u64>) -> (u64, bool) {
        match bytes {
            Some(bytes) => {
                let data = self.per_byte_ps.saturating_mul(bytes);
                (self.fixed_ps.saturating_add(data), true)
            }
            None => (self.fixed_ps, self.per_byte_ps == 0),
        }
    }
}

/// The connection `name` that `owner` declares.
pub(crate) fn connection_named(
    instance: &SystemInstance,
    owner: ComponentInstanceIdx,
    name: &str,
) -> Option<ConnectionInstanceIdx> {
    let mut connections = instance.component(owner).connections.iter().copied();
    connections.find(|&c| {
        let c = &instance.connections[c];
        c.kind != ConnectionKind::Access && c.name.as_str().eq_ignore_ascii_case(name)
    })
}

/// The bytes that one transfer over `conn` moves, if either end says so.
pub(crate) fn bytes_of(instance: &SystemInstance, conn: ConnectionInstanceIdx) -> Option<u64> {
    let conn = &instance.connections[conn];
    [&conn.src, &conn.dst]
        .into_iter()
        .flatten()
        .find_map(|end| {
            let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
            let at = match &end.subcomponent {
                None => conn.owner,
                Some(sub) => (instance.component(conn.owner).children.iter().copied())
                    .find(|&c| same(instance.component(c).name.as_str(), sub.as_str()))?,
            };
            let feature = (instance.component(at).features.iter())
                .map(|&f| &instance.features[f])
                .find(|f| same(f.name.as_str(), end.feature.as_str()))?;
            match feature.kind {
                FeatureKind::EventPort => Some(0),
                _ => feature.data_size_bytes,
            }
        })
}

/// The components `conn` is bound to: by its own binding, or else by that of
/// its owner, which applies to all of the owner's connections.
pub(crate) fn bound_to(
    instance: &SystemInstance,
    conn: ConnectionInstanceIdx,
) -> Vec<ComponentInstanceIdx> {
    const SET: &str = "Deployment_Properties";
    const NAME: &str = "Actual_Connection_Binding";
    let owner = instance.connections[conn].owner;
    let of = |props: &PropertyMap| -> Vec<String> {
        let values = props.get_all(SET, NAME);
        values.into_iter().map(str::to_owned).collect()
    };
    let own = of(instance.properties_for_connection(conn));
    let (values, from) = if own.is_empty() {
        let from = instance.reference_context(owner, SET, NAME);
        (of(instance.properties_for(owner)), from)
    } else {
        (own, instance.connection_reference_context(conn, SET, NAME))
    };
    let mut found = Vec::new();
    for value in &values {
        let lower = value.to_ascii_lowercase();
        for (at, word) in lower.match_indices("reference") {
            let rest = value[at + word.len()..].trim_start();
            let target = rest.strip_prefix('(').and_then(|r| r.split(')').next());
            let bound = target.and_then(|t| instance.resolve_reference(from, t.trim()));
            found.extend(bound.filter(|b| !found.contains(b)));
        }
    }
    found
}

#[cfg(test)]
mod tests;
