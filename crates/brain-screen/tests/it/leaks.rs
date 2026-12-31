//! Every secret bearing input any review of the scrub has named, with the secret in it. A head
//! that prints one again turns this red, so no round undoes what an earlier one hid. A new guard
//! adds its rows here.

use brain_screen::{scrub_title, scrub_url};

use crate::scrub::{api_key, armour, github_token, jwt};

/// Where a row is read: a window title, or an address alone.
#[derive(Clone, Copy, Debug)]
enum As {
    Title,
    Url,
}

fn rows() -> Vec<(As, String, String)> {
    use As::{Title, Url};
    let key = armour("BEGIN", "");
    let mut rows: Vec<(As, String, String)> = [
        // An address in a title, and a secret around it.
        (
            Title,
            r#"password="hunter2 https://a.example" saved"#,
            "hunter2",
        ),
        (Title, r#"password="abc://hunter2""#, "hunter2"),
        (Title, r#"password="abc://hunter2" saved"#, "hunter2"),
        (Title, r#"password="https://a.example hunter2""#, "hunter2"),
        (Title, "password=abc://hunter2", "hunter2"),
        (Title, "password: abc://hunter2", "hunter2"),
        (Title, "password=abc://hunter2 saved", "hunter2"),
        (
            Title,
            "password: https://a.example/login hunter2",
            "hunter2",
        ),
        (Title, "Authorization: Bearer abc://hunter2", "hunter2"),
        (Title, "secret https://a.example: hunter2", "hunter2"),
        (Title, "482913 https://a.example is your code", "482913"),
        (
            Title,
            "Your code for https://acme.example is 482913",
            "482913",
        ),
        (
            Title,
            "password=\u{201c}abc://hunter2\u{201d} saved",
            "hunter2",
        ),
        (
            Title,
            "password=\u{2018}abc://hunter2\u{2019} saved",
            "hunter2",
        ),
        // Userinfo.
        (
            Title,
            "x postgres://admin:p@ss/w0rd@db.example.com/app y",
            "w0rd",
        ),
        (
            Title,
            "x postgres://admin:p@ss?x@db.example.com/app y",
            "p@ss",
        ),
        (
            Title,
            "x postgres://admin:p@ss#x@db.example.com/app y",
            "p@ss",
        ),
        (
            Title,
            "x postgres://admin:p@ss\"w0rd@db.example.com/app y",
            "w0rd",
        ),
        (
            Url,
            "postgres://admin:p@ss/w0rd@db.example.com:5432/app",
            "w0rd",
        ),
        (Url, "https://u:p@a.example/x?k=y@hunter2", "hunter2"),
        (Url, "jdbc:postgresql://u:hunter2@db/app", "hunter2"),
        (Url, "admin:hunter2@db://x", "hunter2"),
        (Url, "postgres://[admin:hunter2]/app", "hunter2"),
        (Url, "postgres://[admin:pa ss]/x", "pa ss"),
        (Url, "postgres://[user:hunter2]/@db/app", "hunter2"),
        (Url, "http://[::1]:hunter2/x", "hunter2"),
        (Url, "my_app://admin hunter2/x", "hunter2"),
        (Url, "x_y://a%3Ahunter2%40db/x", "hunter2"),
        // A path, a query and a prefix.
        (
            Url,
            "https://a.example/verify_4111111111111111",
            "4111111111111111",
        ),
        (Url, "https://a.example/token_secret=hunter2", "hunter2"),
        (
            Url,
            "a.example/p?k=hunter2&next=https://b.example",
            "hunter2",
        ),
        (Url, "a.example?next=x://hunter", "hunter"),
        (Url, "a.example#x://hunter", "hunter"),
        (Title, "4111-1111-1111-1111.https://a.example", "4111"),
        // A page in an address.
        (Url, "data:text/plain,hello", "hello"),
        (Url, "view-source:data:text/html,secret", "secret"),
        (Url, " data:text/html,secret", "secret"),
        (
            Title,
            "data:text/plain,secret notes - Chrome",
            "secret notes",
        ),
        (Title, "javascript:alert(1) - Chrome", "alert"),
        (Title, "javascript:var k='Zq9hunter' - x", "Zq9hunter"),
        (Title, "javascript:document.cookie hunter2 - x", "hunter2"),
        (Title, "data:text,hunter2 words", "hunter2"),
        (
            Title,
            "data:text;base64,aGVsbG8gd29ybGQ= x",
            "aGVsbG8gd29ybGQ",
        ),
        (Title, "data:x;base64,aGVsbG8= x", "aGVsbG8"),
        // Assignments.
        (Title, r#"{"password": "foo\"bar_secret"}"#, "bar_secret"),
        (Title, "password == hunter2", "hunter2"),
        (Title, "password := hunter2", "hunter2"),
        (Title, "password => hunter2", "hunter2"),
        (Title, "password=\"abc\nkeep", "abc"),
        // Bearer and Basic.
        (Title, "Authorization: Bearer  abc123def456", "abc123def456"),
        (Title, "Authorization: Bearer\tabc123def456", "abc123def456"),
        (Title, r#"Bearer "abc123def456""#, "abc123def456"),
        (
            Title,
            "Authorization: Bearer 'abc123def456'",
            "abc123def456",
        ),
        (Title, r#"Bearer \"abc123def456\""#, "abc123def456"),
        (Title, r#"Authorization: Basic "opensesame""#, "opensesame"),
        (Title, r#"Basic "dXNlcjpwYXNz1""#, "dXNlcjpwYXNz"),
        (
            Title,
            r#"{"Authorization": "Basic opensesame"}"#,
            "opensesame",
        ),
        (Title, r#"Authorization: "Basic opensesame""#, "opensesame"),
        (Title, "Authorization=Basic opensesame", "opensesame"),
        (Title, "-H Authorization:'Basic opensesame'", "opensesame"),
        (
            Title,
            r#".header("Authorization", "Basic opensesame")"#,
            "opensesame",
        ),
        (Title, "'Authorization' => 'Basic opensesame'", "opensesame"),
        (
            Title,
            r#"{\"Authorization\": \"Basic opensesame\"}"#,
            "opensesame",
        ),
        (Title, "Authorization - Basic opensesame", "opensesame"),
        (Title, "Basic abc12345", "abc12345"),
        (Title, "Basic abcdefg=", "abcdefg"),
        (
            Title,
            r#"headers["Authorization"] = "Basic opensesame""#,
            "opensesame",
        ),
        (
            Title,
            "req.headers['Authorization']='Basic opensesame'",
            "opensesame",
        ),
        (
            Title,
            r#"("Authorization", `Basic opensesame`)"#,
            "opensesame",
        ),
        (
            Title,
            "Authorization header: Basic opensesame",
            "opensesame",
        ),
        (Title, "data:TEXT,hunter2 words", "hunter2"),
        (Title, "data:x;BASE64,aGVsbG8= x", "aGVsbG8"),
        (Url, "http://localhost:3000/p?k=y@hunter2", "hunter2"),
        (Url, "file:///Users/sam/token_secret=hunter2", "hunter2"),
        (
            Url,
            "a.example/callback?token=hunter2&next=https://b.example",
            "hunter2",
        ),
        (Url, "a.example/reset/x://abc", "abc"),
        (Title, r#"password="a\\" rest"#, r"a\\"),
        (
            Title,
            "password: https://a.example/login - hunter2",
            "hunter2",
        ),
        (
            Title,
            "password: https://a.example/login | hunter2",
            "hunter2",
        ),
        (
            Title,
            "password: (https://a.example/login) hunter2",
            "hunter2",
        ),
        (Url, "a@b://admin hunter2/x", "hunter2"),
        (Url, "u@x://h:hunter2", "hunter2"),
        (Title, "Your verification code is 482 913", "482"),
        (Title, "Your verification code is 482 913", "913"),
        (Title, "Your code is 482-913", "482"),
        (Title, "Your code is 482-913", "913"),
        (Title, "data:text/plain; charset=utf-8,hunter2", "hunter2"),
        (Url, "admin:Zq9/hunter2#x@db.example.com/app", "hunter2"),
        (
            Url,
            "postgres://admin:2024/spring#pw@db.example.com/app",
            "spring",
        ),
        (
            Title,
            "x postgres://admin:2024/spring#pw@db.example.com/app y",
            "spring",
        ),
        (
            Title,
            "x postgres://admin:pa/ss#w\"ord@db.example.com/app y",
            "ord",
        ),
        (
            Title,
            "x postgres://admin:pa/ss#w<ord@db.example.com/app y",
            "ord",
        ),
        (
            Title,
            r#"const authorizationHeader = "Basic opensesame""#,
            "opensesame",
        ),
        (
            Title,
            "authorization_header='Basic opensesame'",
            "opensesame",
        ),
        (
            Title,
            "Authorization-Header: Basic opensesame",
            "opensesame",
        ),
        (
            Title,
            "Authorization header value: Basic opensesame",
            "opensesame",
        ),
        (Url, "a.example/cb?u=me@x://hunter2", "hunter2"),
        (
            Title,
            "password: https://a.example/login - hunter2 saved",
            "hunter2",
        ),
        (Title, "Your code is 482\u{a0}913", "482"),
        (Title, "Your code is 482\u{2009}913", "482"),
        (Title, "Your code is 482\u{202f}913", "482"),
        (
            Title,
            "password: https://a.example/login -\u{a0}hunter2",
            "hunter2",
        ),
        (Title, "password:\u{a0}hunter2", "hunter2"),
        (
            Title,
            "password:\u{a0}https://a.example/login hunter2",
            "hunter2",
        ),
        (Title, "password\u{a0}: hunter2", "hunter2"),
        (Title, "password:\u{2009}hunter2", "hunter2"),
        (Title, "Bearer\u{a0}abc123def456", "abc123def456"),
        (
            Title,
            "Authorization: Basic\u{202f}opensesame",
            "opensesame",
        ),
        (
            Title,
            "Card 4111\u{2009}1111\u{2009}1111\u{2009}1111",
            "1111",
        ),
        (
            Title,
            "Card 4111\u{202f}1111\u{202f}1111\u{202f}1111",
            "1111",
        ),
        (Title, "Your code is 482\u{3000}913", "482"),
        (Title, "://admin:hunter2@example.com", "hunter2"),
        (Title, "${PROTO}://admin:hunter2@db.local", "hunter2"),
        (
            Title,
            "://x#fadmin:pw,pwd=1@https://a.example hunter2",
            "hunter2",
        ),
        (
            Title,
            "://admin:hunter2@example.com/?next=https://a.example",
            "hunter2",
        ),
        (
            Title,
            "${PROTO}://admin:hunter2@db.local/?callback=http://x.test",
            "hunter2",
        ),
        (Title, "://admin:hunter2@https://", "hunter2"),
        (Url, "wifi password:12345", "12345"),
        (
            Url,
            "http://token.a.example:4111111111111111",
            "4111111111111111",
        ),
        (Url, "http://otp:048213", "048213"),
        (Url, "http://otp:98213", "98213"),
        (Title, "://abc://4111111111111111", "4111111111111111"),
        (Title, "x abc://4111111111111111", "4111111111111111"),
        (Title, "://abc://h/data:,Sekrit9x", "Sekrit9x"),
        (Title, "admin:hunter2@://4111111111111111 saved", "hunter2"),
        (Title, "Bearer Sekrit9\u{2019}abcdefgh", "Sekrit9"),
        (Title, "bob@data:text/plain,page-words", "page-words"),
        (Title, "x@javascript:alert('Sekrit9x')", "Sekrit9x"),
        (Title, "@data:,Sekrit9x", "Sekrit9x"),
        (Title, "see me@data:text/plain,Sekrit9x", "Sekrit9x"),
        (
            Title,
            "https://a.example/\"bob@https://u:Sekrit9x@a.example",
            "Sekrit9x",
        ),
        (
            Title,
            "https://a.example/<Sekrit9x@https://a.example",
            "Sekrit9x",
        ),
        (Title, "://Sekrit9x#f@https://a.example", "Sekrit9x"),
        (
            Title,
            "javascript:bob@https://a.example/login,hunter2",
            "hunter2",
        ),
        (
            Title,
            "Issue #42,bob@https://a.example/login,hunter2",
            "hunter2",
        ),
        (
            Title,
            "x 0123456789abcdef0123456789abcdef:Sekrit9x@db://x",
            "Sekrit9x",
        ),
        (
            Title,
            "4111111111111111:Sekrit9x@https://a.example",
            "Sekrit9x",
        ),
        (Title, "admin:Sekrit9x,pwd=1@https://a.example", "Sekrit9x"),
        (
            Title,
            "data:text/plain,bob@https://a.example/page-words",
            "page-words",
        ),
        (
            Title,
            "x,data:text/plain,bob@https://a.example/page-words",
            "page-words",
        ),
        (Title, "password:bob@https://a.example hunter2", "hunter2"),
        (
            Title,
            "password:bob@https://a.example/login,hunter2",
            "hunter2",
        ),
        (Title, "password=admin@ftp://files hunter2", "hunter2"),
        (Title, "token:x@https://a.example/login abc99", "abc99"),
        (Title, "a/b@postgres://bob:hunter2@h/db", "hunter2"),
        (Title, "10/12,bob@https://bob:hunter2@a.example/", "hunter2"),
        (
            Title,
            "docs/bob@https://a.example/x?q=private-thing",
            "private-thing",
        ),
        (
            Title,
            "Issue #42,dev@https://bob:hunter2@git.example/repo",
            "hunter2",
        ),
        (Title, "4111 1111 1111 1111.https://a.example", "1111 1111"),
        (Title, "https://a.example,password: hunter2", "hunter2"),
        (
            Title,
            "\u{201c}https://a.example\u{201d}\u{2014}password: hunter2",
            "hunter2",
        ),
        (
            Title,
            r#"{"password": "https://a.example\"hunter2"}"#,
            "hunter2",
        ),
        (Url, "http://[::1%password=hunter2]/x", "hunter2"),
        (Url, "postgres://[::1%user:hunter2]/@db/app", "hunter2"),
        (Title, "Your code for the brand new flat 204 482 913", "913"),
        (Title, "Basic dXNlcjpwYXNz", "dXNlcjpwYXNz"),
        (Url, "admin hunter2://a.example/x", "hunter2"),
        (Title, "admin:hunter2@db://x", "hunter2"),
        (Title, "admin:hunter2@https://a.example/x", "hunter2"),
        (
            Title,
            "Xk92-Qp47-Lm83-Zv15-Bn64",
            "Xk92-Qp47-Lm83-Zv15-Bn64",
        ),
        (Title, "data: text/plain,secret", "secret"),
        (Title, "://a,db://bob:hunter2@h", "hunter2"),
        (Title, "Room 204 482 913 is your code", "482"),
        (Title, "Room 204 482 913 is your code", "913"),
        (Title, "Room 204 482-913 is your code", "482"),
        (Title, "Room 204 482-913 is your code", "913"),
        (Title, "Your code for flat 204 482 913", "482"),
        (Title, "Your code for flat 204 482 913", "913"),
        (Title, "482913\u{a0}is\u{a0}your code", "482913"),
        (Title, "482913 is\u{2009}your code", "482913"),
        (Title, "482913 is\tyour code", "482913"),
        (Title, "Card 100000007\t4111 1111 1111 1111", "1111 1111"),
        (Title, "Card 100000007 4111 1111 1111 1111", "1111 1111"),
        (
            Title,
            "Card 100000007\u{a0}4111 1111 1111 1111",
            "1111 1111",
        ),
        (
            Title,
            "Card 100000007\u{2009}4111 1111 1111 1111",
            "1111 1111",
        ),
        // A code beside or inside an address.
        (Title, "Your OTP: https://a.example/482913", "482913"),
        (Title, "https://a.example/482913 is your code", "482913"),
        (Title, "https://otp.a.example/482913", "482913"),
        (Url, "https://otp.a.example/482913", "482913"),
        (Url, "https://a.example/code%0A482913", "482913"),
        // A password given to a command, as a terminal title shows it.
        (Title, "docker login -u sam --password hunter2", "hunter2"),
        (Title, "gh auth login --token hunter2", "hunter2"),
        (Title, "mysql -u root -phunter2 app", "hunter2"),
        (Title, "/usr/bin/mysqldump -phunter2 app", "hunter2"),
        (Title, "mysql --password hunter2", "hunter2"),
        (Title, "sshpass -p hunter2 ssh box", "hunter2"),
        (Title, "sshpass -phunter2 ssh box", "hunter2"),
        (Title, "redis-cli -a hunter2", "hunter2"),
        (Title, "export DB_PASS=hunter2", "hunter2"),
        (Title, "SMTP_PASS=hunter2 node send.js", "hunter2"),
        (Title, "db-pass: hunter2", "hunter2"),
        (
            Title,
            "docker login -u sam -p hunter2 registry.example",
            "hunter2",
        ),
        (Title, "az login -u sam -p hunter2", "hunter2"),
        (Title, "sqlcmd -U sa -P hunter2", "hunter2"),
        (Title, "ldapsearch -x -w hunter2", "hunter2"),
        (Title, "mongosh -u sam -p hunter2", "hunter2"),
        (Title, "zip -P hunter2 a.zip notes", "hunter2"),
        (Title, "wget --http-password=hunter2 a.example", "hunter2"),
        (Title, "wget --http-password hunter2 a.example", "hunter2"),
        (Title, "deploy --api-key hunter2", "hunter2"),
        (Title, "deploy --client-secret hunter2", "hunter2"),
        (Title, "sshpass -P prompt -p hunter2 ssh box", "hunter2"),
        (Title, "deploy --api-key=hunter2", "hunter2"),
        // A code that leads a subject.
        (Title, "482913 - Your Verification Code", "482913"),
        (Title, "482913 \u{2014} your sign in code", "482913"),
        (Title, "482913 (your one-time code)", "482913"),
        (Title, "482-913 [login code]", "482"),
        (Title, "482-913 [login code]", "913"),
        // A sign-in code of letters and digits.
        (Title, "Slack confirmation code: K8J-2QD", "K8J-2QD"),
        (Title, "Your code: KQZ-JXW", "KQZ-JXW"),
        (Title, "K8J-2QD is your code", "K8J-2QD"),
        // Tokens.
        (Title, "Qwertyuiopasdfgh48291", "Qwertyuiopasdfgh48291"),
    ]
    .into_iter()
    .map(|(at, input, secret)| (at, input.to_string(), secret.to_string()))
    .collect();
    let token = github_token();
    let jwt = jwt();
    let api_key = api_key();
    rows.extend([
        (
            Url,
            format!("https://a.example/token-{token}"),
            token.clone(),
        ),
        (Url, format!("https://a.example/reset-{jwt}"), jwt.clone()),
        (
            Title,
            format!("{api_key}.https://a.example"),
            api_key.clone(),
        ),
        (Title, format!("{api_key}://a.example"), api_key.clone()),
        (Title, format!("{jwt}.https://a.example"), jwt.clone()),
        (
            Title,
            format!("a\n{key}\nMIIEsecretbody\nhttps://a.example/x tail"),
            "MIIEsecret".into(),
        ),
        (
            Title,
            format!("{key}\nMIIEvQIBADANBgkq\nhttps://a.example/x tail"),
            "MIIEvQ".into(),
        ),
    ]);
    let sk = ["s", "k-abcdefghijklmnopqrstuvwx"].concat();
    rows.push((Url, format!("https://{sk}"), sk.clone()));
    rows.push((Title, format!("://abc://{sk}"), sk.clone()));
    let ghp = ["gh", "p_a1B2a1B2a1B2a1B2a1B2"].concat();
    rows.push((
        Title,
        format!("{ghp}:Sekrit9x@https://a.example"),
        "Sekrit9x".into(),
    ));
    let akia = ["AK", "IAQWERTYUIOPASDFGH"].concat();
    rows.push((
        Title,
        format!("{akia}:Sekrit9x@https://a.example"),
        "Sekrit9x".into(),
    ));
    rows.push((
        Title,
        format!("{jwt}:Sekrit9x@https://a.example"),
        "Sekrit9x".into(),
    ));
    rows.push((
        Title,
        "Qwertyuiopasdfgh48291:Sekrit9x@https://a.example".into(),
        "Sekrit9x".into(),
    ));
    let live = ["sk", "_live_51HxYz"].concat();
    rows.push((Title, format!("{live}.https://a.example"), live.clone()));
    for page in [
        "data:a,b",
        "data:text/plain,a",
        "javascript:x",
        "javascript:void(0)",
    ] {
        rows.push((
            Title,
            format!("{page} {key}\nMIIEsecretbodyline"),
            "MIIEsecret".into(),
        ));
    }
    // Put together here: a scanner for secrets reads the whole line as curl's password.
    let (short, long) = ("-u", "--user");
    for line in [
        format!("curl {short} admin:hunter2 https://a.example/v1"),
        format!("curl {short}admin:hunter2 a.example"),
        format!("curl {long} 'admin:my hunter2' a.example"),
        format!("curl {long}=admin:hunter2 a.example"),
        format!("curl -s{} admin:hunter2 a.example", &short[1..]),
        format!("curl {short} alice:\"my hunter2\" a.example"),
        format!("curl {short} \"alice: hunter2\" a.example"),
        format!("sh -c \"curl {short} admin:hunter2 a.example\""),
        format!("cat body|curl {short} admin:hunter2 a.example"),
        format!("x=$(curl {short} admin:hunter2 a.example)"),
        format!("`curl {short} admin:hunter2 a.example`"),
    ] {
        rows.push((Title, line, "hunter2".into()));
    }
    rows
}

#[test]
fn no_named_secret_is_ever_printed() {
    let leaks: Vec<String> = rows()
        .into_iter()
        .filter_map(|(at, input, secret)| {
            assert!(input.contains(&secret), "{input:?} holds no {secret:?}");
            let out = match at {
                As::Title => scrub_title(&input),
                As::Url => scrub_url(&input),
            };
            out.contains(&secret)
                .then(|| format!("{at:?} {input:?} printed {secret:?}: {out:?}"))
        })
        .collect();
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
}

/// Ordinary titles the leak rules must leave whole.
#[test]
fn ordinary_titles_near_the_leak_rules_are_kept() {
    for t in [
        "javascript:x\nsee a.example",
        "JavaScript:Closures - developer.example.org",
        "Big data: Q3 - Sheets, Q4",
    ] {
        assert_eq!(scrub_title(t), t);
    }
}

/// Accepted over redaction: a word after `Authorization` and any separator, then `Basic`, is
/// taken for a token, since a list of separators kept missing one and a leak is worse.
#[test]
fn a_title_naming_authorization_then_basic_loses_a_word() {
    assert_eq!(
        scrub_title("Authorization - Basic Concepts - Docs"),
        "Authorization - Basic [SECRET] - Docs"
    );
}

/// Command lines and code words that look near a password or a code, and hold neither.
#[test]
fn ordinary_command_and_code_titles_are_kept() {
    for t in [
        "git push -u origin main",
        "docker run -u 1000:1000 alpine",
        "ssh -p 2222 box",
        "cargo build -p brain-screen",
        "compass_passenger: 4",
        "Code review ABC-123",
        "curl tutorial",
        "How to use curl - Google Search",
        "docker login - Docs",
        "docker run -p 8080:80 nginx",
        "Room 4829 - Booking",
        "Model X-100 and ABC-DEF",
    ] {
        assert_eq!(scrub_title(t), t);
    }
}

/// A pull request or a page of a project with capitals in its name is a place, not a token.
#[test]
fn addresses_and_paths_naming_capitalised_words_are_kept() {
    for url in [
        "https://github.com/OpenAI/whisper/pull/12",
        "https://github.com/acme/MyProject/pull/45",
        "https://stackoverflow.com/questions/12345678/why-is-my-iPhone-slow",
        "https://en.wikipedia.org/wiki/List_of_Intel_CPUs_2024",
    ] {
        assert_eq!(scrub_url(url), url);
    }
    for title in [
        "OpenAI/whisper/pull/12 - GitHub",
        "vim ~/Documents/MyApp/src/v2/main.rs",
    ] {
        assert_eq!(scrub_title(title), title);
    }
}
