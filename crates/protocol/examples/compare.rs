//! Compares versions the way lightmon does, to check it against the real tools:
//! reads `scheme a b` lines and prints -1, 0 or 1 for each.
use lightmon_protocol::version::Scheme;

fn main() {
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let f: Vec<&str> = line.split(' ').collect();
        let scheme = match f[0] {
            "deb" => Scheme::Deb,
            "rpm" => Scheme::Rpm,
            _ => Scheme::Apk,
        };
        println!("{}", scheme.compare(f[1], f[2]) as i8);
    }
}
