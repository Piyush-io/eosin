fn main() {
    // First, while the process is single-threaded: an update's swap, or its readiness handshake.
    wsi_desktop::update::intercept();
    wsi_desktop::run();
}
