fn words(raw: &str, key: &str) -> Option<String> {
    brain_note::Split::parse(raw).fm.unwrap()?.words(key)
}

#[test]
fn a_value_over_several_lines_is_read_as_one_line_of_words() {
    let raw = "---\ndescription: >\n  one\n  two\nname: x\n---\nx\n";
    assert_eq!(words(raw, "description").as_deref(), Some("one two"));
    let raw = "---\ndescription:\n  one\n  two\n---\nx\n";
    assert_eq!(words(raw, "description").as_deref(), Some("one two"));
}

#[test]
fn a_list_or_a_mapping_is_no_words() {
    assert_eq!(
        words("---\ndescription:\n  - a\n---\nx\n", "description"),
        None
    );
    assert_eq!(
        words("---\ndescription:\n  a: b\n---\nx\n", "description"),
        None
    );
}

#[test]
fn an_alias_chain_is_no_words_and_is_never_expanded() {
    let mut other = String::from("x: [&a0 [x, x, x, x, x, x, x, x, x, x]");
    for level in 1..12 {
        let before = level - 1;
        other += &format!(
            ", &a{level} [{}]",
            vec![format!("*a{before}"); 10].join(", ")
        );
    }
    other += "]";
    let raw = format!("---\n{other}\ndescription: >\n  one\n---\nx\n");
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(words(&raw, "description")));
    assert_eq!(
        answer.recv_timeout(std::time::Duration::from_secs(10)),
        Ok(None)
    );
}

#[test]
fn deep_nesting_costs_no_stack() {
    let raw = format!(
        "---\nfoo:\n{}\ndescription: >\n  one\n---\nx\n",
        "? ".repeat(5000)
    );
    let read = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || words(&raw, "description"))
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(read.as_deref(), Some("one"));
}

#[test]
fn a_complex_key_after_the_key_does_not_take_its_value() {
    let raw = "---\ndescription: >\n  one\n? [a]\n: other\n---\nx\n";
    assert_eq!(words(raw, "description").as_deref(), Some("one"));
}

#[test]
fn a_collection_written_after_a_plain_value_is_no_words() {
    let raw = "---\n\"description\": one\ndescription:\n  - a\n---\nx\n";
    assert_eq!(words(raw, "description"), None);
}
