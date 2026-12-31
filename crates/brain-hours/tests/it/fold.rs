//! What a name is found beside.

use brain_hours::fold;

/// Every number and every character that decomposes to a letter or digit, and every key cap,
/// but the plain letters and decimal digits, which are part of the word they are typed against.
#[test]
fn no_sign_typed_against_a_name_hides_it() {
    use GeneralCategory::*;
    use unicode_general_category::{GeneralCategory, get_general_category};
    use unicode_normalization::UnicodeNormalization;

    let plain = |c| {
        matches!(
            get_general_category(c),
            UppercaseLetter | LowercaseLetter | TitlecaseLetter | OtherLetter | DecimalNumber
        )
    };
    let number = |c| matches!(get_general_category(c), LetterNumber | OtherNumber);
    let signs = (char::MIN..=char::MAX).filter(|&c| {
        let decomposed = || std::iter::once(c).nfkd().filter(|&d| d != c);
        !plain(c) && (number(c) || decomposed().any(|d| plain(d) || number(d)))
    });
    let key_caps = "#*0123456789"
        .chars()
        .flat_map(|c| [format!("{c}\u{fe0f}\u{20e3}"), format!("{c}\u{20e3}")]);
    let hidden: Vec<String> = (signs.map(String::from).chain(key_caps))
        .flat_map(|sign| [format!("{sign}Acme"), format!("Acme{sign}")])
        .filter(|title| !fold(title).contains(" acme "))
        .collect();
    assert_eq!(hidden, Vec::<String>::new());
}
