//! Manual desktop smoke test. Choosing a destination does not write a file.
use meneau_window::dialog::{FileDialog, pick_file, save_file};

fn main() {
    let open = FileDialog::new().set_title("Select a file or cancel");
    println!("Open {:?}", pick_file(&open));
    let save = FileDialog::new()
        .set_title("Choose a destination or cancel")
        .set_file_name("sample.txt");
    println!("Save {:?}", save_file(&save));
}
