//! Print the generated KCL schema: `cargo run -q > fleetr.k`.
fn main() {
    print!("{}", fleetr_schema::generate());
}
