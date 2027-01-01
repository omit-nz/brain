use brain_note::whole_escapes;

#[test]
fn only_half_a_surrogate_pair_is_replaced() {
    for (from, to) in [
        (r"\ud83d\ude00", r"\ud83d\ude00"),
        (r"\ud83d", r"\ufffd"),
        (r"\ude00", r"\ufffd"),
        (r"\ud83d\ud83d\ude00", r"\ufffd\ud83d\ude00"),
        (r"\\ud83d", r"\\ud83d"),
        (r"\\\ud83d \u00e9 é\n", r"\\\ufffd \u00e9 é\n"),
        (r"\é \u12", r"\é \u12"),
        ("end\\", "end\\"),
    ] {
        assert_eq!(whole_escapes(from), to, "{from}");
    }
}
