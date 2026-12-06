use brain_note::prose;

/// Whether a line saying `seen` is read as text rather than code.
fn read(body: &str) -> bool {
    prose(body).any(|line| line.contains("seen"))
}

#[test]
fn what_is_inside_a_block_is_not_read() {
    for body in [
        "1. ```sh\n   # seen\n   ```",
        // A block a little way in may hold lines further left than its marks.
        "  ```\n# seen\n  ```",
        // A blank line inside a nested block does not end it.
        "10. ```\n    a\n\n    seen\n    ```",
        // A tab after the marker, and code indented by tabs under it.
        "-\t```\n\tseen\n\t```",
        "\t- ```\n\t\tseen\n\t\t```",
    ] {
        assert!(!read(body), "{body:?}");
    }
}

#[test]
fn what_opens_no_block_hides_nothing() {
    for body in [
        "~5 minutes\nseen",
        "~~gone~~\nseen",
        "`brain due`\nseen",
        // Tabs are four columns, so a bullet two tabs deep holds its tab-indented code.
        "\t\t- ```\n\t\t\tls\n\t\t\t```\n\nseen",
        "\t1. ```\n\t\tls\n\t\t```\n\nseen",
        "\t- ```\n\t\tls\n\t\t```\n\nseen",
    ] {
        assert!(read(body), "{body:?}");
    }
}

#[test]
fn a_heading_inside_code_is_not_the_title() {
    let title = |raw: &str| {
        brain_note::Note::parse(
            std::path::Path::new("dir/setup guide.md"),
            raw,
            brain_note::Place::Kept,
        )
        .title
    };
    assert_eq!(
        title("intro\n\n```sh\n# install deps\n```\n"),
        "setup guide"
    );
    assert_eq!(
        title("~~~\n# install it\n~~~\n\n# Real title\n\nbody\n"),
        "Real title"
    );
}

#[test]
fn a_block_opened_in_a_list_item_ends_with_the_item() {
    for body in [
        "- ```\n  x\n\ntext\n# Title\n",
        "- ~~~ marks a wave\n\ntext\n# Title\n",
        "- a\n  ```\n  x\n\ntext\n# Title\n",
        "1. a\n   ~~~ marks a wave\n\ntext\n# Title\n",
        "- a\n\n  ```\n  x\n\ntext\n# Title\n",
        "-\n  ```\n  x\n\ntext\n# Title\n",
    ] {
        let seen: Vec<&str> = brain_note::prose(body).collect();
        assert!(seen.contains(&"# Title"), "{body:?}");
    }
    let inside: Vec<&str> = brain_note::prose("- ```\n  # in\n  ```\n# out\n").collect();
    assert_eq!(inside, ["# out"]);
    let later: Vec<&str> = brain_note::prose("- a\n  ```\n  # in\n  ```\n# out\n").collect();
    assert_eq!(later, ["- a", "# out"]);
}

#[test]
fn a_block_after_a_list_has_ended_runs_to_the_end_of_the_note() {
    let seen: Vec<&str> = brain_note::prose("- a\n\n```\nx\n\n# Title\n").collect();
    assert_eq!(seen, ["- a", ""]);
}

#[test]
fn an_empty_item_holds_only_what_is_two_columns_in() {
    let seen: Vec<&str> = brain_note::prose("-\n ```\n x\n\ntext\n# Title\n").collect();
    assert!(!seen.contains(&"# Title"), "{seen:?}");
}
