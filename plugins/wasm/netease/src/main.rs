mod api;
mod crypto;

use wildstring_plugin_sdk as sdk;

fn main() {
    sdk::run(
        api::handle_search,
        api::handle_metadata,
        api::handle_lyrics,
        api::auth_qr_start,
        api::auth_qr_poll,
    );
}
