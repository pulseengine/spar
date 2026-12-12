// Planted by the kani-failing-harness control: a harness whose assertion
// fails for x = 255, so `cargo kani` must report VERIFICATION FAILED.
#[cfg(kani)]
#[kani::proof]
fn zz_plant_kani_red() {
    let x: u8 = kani::any();
    assert!(x < 255);
}
