//! Prints the PC status block as the brain gets it, and how long reading it took.

fn main() {
    let s = ms_pc::gather();
    for l in s.lines() {
        println!("{l}");
    }
    println!("(read in {} ms)", s.took_ms);
}
