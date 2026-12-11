fn main() {
    println!("cargo:rerun-if-changed=csrc/oslog.c");
    cc::Build::new().file("csrc/oslog.c").compile("ember_oslog");
}
