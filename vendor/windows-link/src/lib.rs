//! Drop-in replacement for the `windows-link` crate.
//!
//! The original uses `raw-dylib`, which on the windows-gnu toolchain needs a
//! complete binutils (`dlltool` + `as`) that rustup does not ship. The only
//! user here is `parking_lot_core`, and it imports nothing but `kernel32`,
//! which the standard library already links.
#![no_std]

#[macro_export]
macro_rules! link {
    ($library:literal $abi:literal $($link_name:literal)? fn $($function:tt)*) => (
        extern $abi {
            $(#[link_name=$link_name])?
            pub fn $($function)*;
        }
    )
}
