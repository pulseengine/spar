# spar instance and analyze JSON, v1

Status: **v1**, from spar v0.50.0 (#673).

## Purpose

Three spar commands print JSON that other tools read:

| command | top-level keys |
|---|---|
| `spar instance --format json` | `schema_version` plus the keys of the root [instance node](#instance-node) |
| `spar instance --format json --analyze` | `schema_version`, `instance` (an instance node), `diagnostics` (analysis diagnostics) |
| `spar analyze --format json` | `schema_version`, `root`, `packages`, `instance` (an instance node or `null`), `diagnostics` (analysis diagnostics) |

`schema_version` is an integer. This document describes version `1`. It
appears once, at the top level; child nodes do not repeat it.

## What changes the version

- **Raises `schema_version`:** removing a key listed below, renaming one,
  changing a value's JSON type, or changing what a value means (for example,
  a unit).
- **Does not raise it:** adding a key, adding a value to an enumerated field
  (a new `category`, `kind`, `severity` or `analysis` name), or adding a
  variant to `typed_properties` or a diagnostic's `data`. A reader should
  ignore keys and values it does not know.

`crates/spar-cli/tests/instance_json_contract.rs` checks the key sets below
on the zwinger reference mesh. Any change to them fails that test, so a
change has to update this document and the test together. A removal or a
rename also raises `JSON_SCHEMA_VERSION` in `crates/spar-cli/src/main.rs`.

## Instance node

| key | type | always present |
|---|---|---|
| `name` | string | yes |
| `category` | string, AADL category in lowercase (`system`, `process`, `thread`, …) | yes |
| `package` | string | yes |
| `type_name` | string | yes |
| `impl_name` | string or `null` | yes |
| `features` | array of [features](#feature) | yes |
| `connections` | array of [connections](#connection) | yes |
| `children` | array of instance nodes | yes |
| `diagnostics` | array of strings: instantiation diagnostics for this node | yes |
| `array_index` | integer, 1-based, on an element of an array subcomponent | no |
| `properties` | object: property name (`Set::Name` or `Name`) to raw AADL text | no, omitted when empty |
| `typed_properties` | object: the same keys, as typed values (#563) | no, omitted when empty |

## Feature

| key | type | always present |
|---|---|---|
| `name` | string | yes |
| `kind` | string, e.g. `DataPort`, `EventPort`, `BusAccess` | yes |
| `direction` | `In`, `Out`, `InOut` or `null` | yes |
| `array_index` | integer | no |
| `properties` | object, as on a node | no, omitted when empty |
| `typed_properties` | object, as on a node | no, omitted when empty |

## Connection

| key | type | always present |
|---|---|---|
| `name` | string | yes |
| `kind` | string, e.g. `Port`, `Access` | yes |
| `is_bidirectional` | boolean | yes |
| `source` | string (`sub.feature` or `feature`) or `null` | yes |
| `destination` | string, as `source`, or `null` | yes |
| `properties` | object, as on a node | no, omitted when empty |
| `typed_properties` | object, as on a node | no, omitted when empty |

## Analysis diagnostic

The top-level `diagnostics` of `analyze` and of `instance --analyze`.

| key | type | always present |
|---|---|---|
| `severity` | `error`, `warning` or `info` | yes |
| `message` | string, English, for people; its wording is not stable | yes |
| `path` | array of strings: instance names from the root down | yes |
| `analysis` | string: the analysis that produced it | yes |
| `data` | object whose shape depends on `analysis` (#674) | no |

`data` shapes in v1:

| `analysis` | diagnostic | `data` keys |
|---|---|---|
| `emv2_propagation` | error propagation chain | `error_type`, `origin`, `downstream` (array), `chain_length` |
| `wctt` | `WcttBound` | `stream`, `source`, `destination`, `bound_ps`, `hops` |
| `mode_reachability`, `mode_check` | a mode transition | `component`, `transition`, `source`, `destination`, `trigger` (string or `null`) |

Instance paths inside `data` are dotted, starting at the root
implementation (`Mesh.TwoNodes.e_lan`).

## Not covered by v1

- `packages` in `analyze` output: a dump of spar's HIR packages. Its shape
  follows spar's internals and may change in any release.
- The text, SARIF and other output formats.
- The order of keys within an object. Array order is the model's
  declaration order, but v1 does not promise it.
