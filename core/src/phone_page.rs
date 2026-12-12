//! The phone's page, embedded in the binary: the Expo app's web export
//! (`npm run build:web` in mobile/).

use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../mobile/dist"]
pub struct Page;
