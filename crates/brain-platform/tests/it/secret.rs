//! The secret store's interface as the plan freezes it. These pin names and signatures only: the
//! behaviour comes with Task 9, and none of it is called here.

use std::io;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, SERVICE};
use zeroize::Zeroizing;

type Loaded = io::Result<Option<Zeroizing<Vec<u8>>>>;

#[test]
fn the_secret_store_keeps_its_four_signatures() {
    let _: fn(&Dirs, &str, &[u8]) -> io::Result<()> = secret::store;
    let _: fn(&Dirs, &str) -> Loaded = secret::load;
    let _: fn(&Dirs, &str) -> io::Result<()> = secret::forget;
    let _: fn() -> [u8; 32] = secret::machine_hash;
}

#[test]
fn every_secret_lives_under_one_service() {
    assert_eq!(SERVICE, "nz.omit.brain.sync");
}
