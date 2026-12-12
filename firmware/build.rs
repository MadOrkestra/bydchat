fn main() {
    // linkall.x must be the last linker script, so it is passed as a link arg
    // rather than through a linker-script list.
    println!("cargo:rustc-link-arg=-Tlinkall.x");
}
