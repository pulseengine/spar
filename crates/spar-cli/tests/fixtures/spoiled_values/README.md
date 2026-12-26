# Models for `spoiled_values.rs`

The test changes every value of these models once and checks that spar notices.

The files end in `.aadl.txt` on purpose. They are test inputs, not examples:
they use property sets that only spar knows, and OSATE rejects them.
`first_party_legality.rs` and `osate_agreement.rs` take every `.aadl` file in
the repository for a model that a user may open in OSATE. Do not rename them.
