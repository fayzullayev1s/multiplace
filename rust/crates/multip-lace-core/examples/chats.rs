//! `chats <app> <profile>` lists; `chats <app> <from> <to> <id…|all>` copies. For trying by hand,
//! with MULTIP_LACE_HOME pointing at a throwaway folder.
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        for c in multip_lace_core::chats::list(&a[0], &a[1]).unwrap() {
            println!("{} {} {:?} {} {}", c.id, c.updated, c.title, c.folder, if c.archived { "archived" } else { "" });
        }
        return;
    }
    let ids = if a[3] == "all" {
        multip_lace_core::chats::list(&a[0], &a[1]).unwrap().into_iter().map(|c| c.id).collect()
    } else {
        a[3..].to_vec()
    };
    println!("{:?}", multip_lace_core::chats::copy(&a[0], &a[1], &a[2], &ids));
}
