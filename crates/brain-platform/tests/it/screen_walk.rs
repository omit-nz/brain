use brain_platform::screen::{AxNode, LinkKind, Search, WalkBudget, find, walk};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct FakeNode {
    id: &'static str,
    role: Option<&'static str>,
    subrole: Option<&'static str>,
    text: Option<&'static str>,
    url: Option<&'static str>,
    children: Option<Vec<FakeNode>>,
    reads: Rc<RefCell<Vec<String>>>,
}

impl FakeNode {
    fn log(&self, what: &str) {
        self.reads.borrow_mut().push(format!("{}.{what}", self.id));
    }
}

impl AxNode for FakeNode {
    fn role(&self) -> Option<String> {
        self.log("role");
        self.role.map(str::to_string)
    }
    fn subrole(&self) -> Option<String> {
        self.log("subrole");
        self.subrole.map(str::to_string)
    }
    fn text(&self) -> Option<String> {
        self.log("text");
        self.text.map(str::to_string)
    }
    fn url(&self) -> Option<String> {
        self.log("url");
        self.url.map(str::to_string)
    }
    fn children(&self) -> Option<Vec<Self>> {
        self.log("children");
        self.children.clone()
    }
}

struct Tree(Rc<RefCell<Vec<String>>>);

impl Tree {
    fn new() -> Self {
        Tree(Rc::new(RefCell::new(Vec::new())))
    }

    fn node(&self, id: &'static str, role: &'static str) -> FakeNode {
        FakeNode {
            id,
            role: Some(role),
            subrole: None,
            text: None,
            url: None,
            children: Some(Vec::new()),
            reads: self.0.clone(),
        }
    }

    fn reads_of(&self, id: &str) -> Vec<String> {
        let prefix = format!("{id}.");
        self.0
            .borrow()
            .iter()
            .filter(|r| r.starts_with(&prefix))
            .cloned()
            .collect()
    }
}

fn text(mut n: FakeNode, t: &'static str) -> FakeNode {
    n.text = Some(t);
    n
}

fn with(mut n: FakeNode, children: Vec<FakeNode>) -> FakeNode {
    n.children = Some(children);
    n
}

fn unreadable(mut n: FakeNode) -> FakeNode {
    n.children = None;
    n
}

fn link(mut n: FakeNode, url: &'static str) -> FakeNode {
    n.url = Some(url);
    n
}

fn roomy() -> WalkBudget {
    WalkBudget {
        max_nodes: 10_000,
        deadline: Instant::now() + Duration::from_secs(60),
    }
}

fn login_form(t: &Tree, secure: FakeNode) -> FakeNode {
    with(
        t.node("window", "AXWindow"),
        vec![with(
            t.node("web", "AXWebArea"),
            vec![
                text(t.node("heading", "AXStaticText"), "Sign in to GitHub"),
                text(t.node("user", "AXTextField"), "robin"),
                secure,
                text(t.node("after", "AXStaticText"), "Forgot password?"),
            ],
        )],
    )
}

#[test]
fn walk_collects_static_text_and_text_areas() {
    let t = Tree::new();
    let root = with(
        t.node("window", "AXWindow"),
        vec![
            text(t.node("button", "AXButton"), "Close"),
            with(
                t.node("group", "AXGroup"),
                vec![
                    text(t.node("a", "AXStaticText"), "  Quarterly plan  "),
                    text(t.node("empty", "AXStaticText"), "   "),
                    text(t.node("b", "AXTextArea"), "notes for acme"),
                    text(t.node("field", "AXTextField"), "search terms"),
                ],
            ),
            text(t.node("c", "AXStaticText"), "Last line"),
        ],
    );

    let out = walk(&root, &roomy(), None);

    assert_eq!(out.text, "Quarterly plan\nnotes for acme\nLast line");
    assert!(out.links.is_empty());
    assert!(t.reads_of("button").iter().all(|r| r != "button.text"));
}

#[test]
fn walk_skips_secure_role_subtree() {
    let t = Tree::new();
    let secure = with(
        t.node("pw", "AXSecureTextField"),
        vec![text(t.node("pwtext", "AXStaticText"), "hunter2")],
    );
    let root = login_form(&t, secure);

    let out = walk(&root, &roomy(), None);

    assert_eq!(out.text, "Sign in to GitHub\nForgot password?");
    assert!(!out.text.contains("hunter2"));
    assert_eq!(t.reads_of("pw"), vec!["pw.role"]);
    assert!(t.reads_of("pwtext").is_empty());
}

#[test]
fn walk_skips_secure_subrole_subtree() {
    for role in ["AXTextField", "AXGroup"] {
        let t = Tree::new();
        let mut secure = with(
            t.node("pw", role),
            vec![text(t.node("pwtext", "AXStaticText"), "hunter2")],
        );
        secure.subrole = Some("AXSecureTextField");
        secure.text = Some("hunter2");
        let root = login_form(&t, secure);

        let out = walk(&root, &roomy(), Some("linkedin.com"));

        assert_eq!(out.text, "Sign in to GitHub\nForgot password?");
        assert!(
            t.reads_of("pw")
                .iter()
                .all(|r| r == "pw.role" || r == "pw.subrole")
        );
        assert!(t.reads_of("pwtext").is_empty());
    }
}

#[test]
fn walk_stops_at_node_budget_and_deadline() {
    let t = Tree::new();
    let root = with(
        t.node("window", "AXWindow"),
        vec![
            text(t.node("one", "AXStaticText"), "one"),
            text(t.node("two", "AXStaticText"), "two"),
            text(t.node("three", "AXStaticText"), "three"),
            text(t.node("four", "AXStaticText"), "four"),
        ],
    );

    let three_nodes = WalkBudget {
        max_nodes: 3,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    assert_eq!(walk(&root, &three_nodes, None).text, "one\ntwo");
    assert!(t.reads_of("three").is_empty());

    let t = Tree::new();
    let root = with(
        t.node("window", "AXWindow"),
        vec![text(t.node("one", "AXStaticText"), "one")],
    );
    let expired = WalkBudget {
        max_nodes: 10_000,
        deadline: Instant::now(),
    };
    let out = walk(&root, &expired, None);
    assert_eq!(out.text, "");
    assert!(t.0.borrow().is_empty());
}

#[test]
fn walk_collects_linkedin_profile_links_only_when_asked() {
    let t = Tree::new();
    let feed = || {
        with(
            t.node("window", "AXWindow"),
            vec![with(
                t.node("web", "AXWebArea"),
                vec![
                    with(
                        link(
                            t.node("author", "AXLink"),
                            "https://www.linkedin.com/in/SatyaNadella?trk=organization_guest_main-feed-card_feed-actor-name",
                        ),
                        vec![text(t.node("name", "AXStaticText"), "Satya Nadella")],
                    ),
                    link(
                        t.node("again", "AXLink"),
                        "https://nz.linkedin.com/in/satyanadella/",
                    ),
                    link(
                        t.node("company", "AXLink"),
                        "https://www.linkedin.com/company/microsoft/about/?trk=feed-actor-name",
                    ),
                    link(
                        t.node("school", "AXLink"),
                        "https://www.linkedin.com/school/uoa/",
                    ),
                    link(
                        t.node("escaped", "AXLink"),
                        "https://www.linkedin.com/in/ivan-marco-tvrdei%C4%87-b8b6461b/",
                    ),
                    link(t.node("feed", "AXLink"), "https://www.linkedin.com/feed/"),
                    link(t.node("bare", "AXLink"), "https://www.linkedin.com/in/"),
                    link(t.node("evil", "AXLink"), "https://evil-linkedin.com/in/jo"),
                    link(
                        t.node("slash", "AXLink"),
                        "https://evil.com\\@linkedin.com/in/jo",
                    ),
                    link(t.node("other", "AXLink"), "https://example.com/in/jo"),
                    link(t.node("ftp", "AXLink"), "ftp://linkedin.com/in/jo"),
                    link(t.node("bad", "AXLink"), "https://linkedin.com/in/%E0%A4%A"),
                ],
            )],
        )
    };

    let out = walk(&feed(), &roomy(), None);
    assert_eq!(out.text, "Satya Nadella");
    assert!(out.links.is_empty());
    assert!(t.0.borrow().iter().all(|r| !r.ends_with(".url")));

    let out = walk(&feed(), &roomy(), Some("linkedin.com"));
    assert_eq!(out.text, "Satya Nadella");
    assert_eq!(
        out.links,
        vec![
            (
                LinkKind::Profile,
                "linkedin.com/in/satyanadella".to_string()
            ),
            (
                LinkKind::Company,
                "linkedin.com/company/microsoft".to_string()
            ),
            (LinkKind::Company, "linkedin.com/school/uoa".to_string()),
            (
                LinkKind::Profile,
                "linkedin.com/in/ivan-marco-tvrdeić-b8b6461b".to_string()
            ),
        ]
    );
}

#[test]
fn walk_skips_node_without_role_and_its_subtree() {
    let t = Tree::new();
    let mut unknown = with(
        t.node("unknown", "AXGroup"),
        vec![text(t.node("pwtext", "AXStaticText"), "hunter2")],
    );
    unknown.role = None;
    let root = login_form(&t, unknown);

    let out = walk(&root, &roomy(), None);

    assert_eq!(out.text, "Sign in to GitHub\nForgot password?");
    assert_eq!(t.reads_of("unknown"), vec!["unknown.role"]);
    assert!(t.reads_of("pwtext").is_empty());
}

#[test]
fn walk_skips_text_field_subtree() {
    let t = Tree::new();
    let field = with(
        t.node("pw", "AXTextField"),
        vec![text(t.node("pwtext", "AXStaticText"), "hunter2")],
    );
    let root = login_form(&t, field);

    let out = walk(&root, &roomy(), None);

    assert_eq!(out.text, "Sign in to GitHub\nForgot password?");
    assert_eq!(t.reads_of("pw"), vec!["pw.role"]);
    assert!(t.reads_of("pwtext").is_empty());
}

#[test]
fn walk_takes_text_area_text_without_its_children() {
    let t = Tree::new();
    let root = with(
        t.node("window", "AXWindow"),
        vec![with(
            text(t.node("area", "AXTextArea"), "first paragraph"),
            vec![text(t.node("para", "AXStaticText"), "first paragraph")],
        )],
    );

    let out = walk(&root, &roomy(), None);

    assert_eq!(out.text, "first paragraph");
    assert!(t.reads_of("para").is_empty());
}

#[test]
fn find_reports_unknown_when_a_children_read_fails() {
    let t = Tree::new();
    let root = with(
        t.node("window", "AXWindow"),
        vec![
            unreadable(t.node("view", "AXGroup")),
            t.node("toolbar", "AXToolbar"),
        ],
    );
    assert!(matches!(find(root, "AXWebArea", 400), Search::Unknown));
}

#[test]
fn find_tells_found_from_absent_over_a_readable_tree() {
    let t = Tree::new();
    let tree = |area: &'static str| {
        with(
            t.node("window", "AXWindow"),
            vec![with(t.node("view", "AXGroup"), vec![t.node("area", area)])],
        )
    };
    assert!(
        matches!(find(tree("AXWebArea"), "AXWebArea", 400), Search::Found(n) if n.id == "area")
    );
    assert!(matches!(
        find(tree("AXScrollArea"), "AXWebArea", 400),
        Search::Absent
    ));
}

#[test]
fn walk_keeps_the_text_beside_an_unreadable_subtree() {
    let t = Tree::new();
    let root = with(
        t.node("window", "AXWindow"),
        vec![
            unreadable(t.node("view", "AXGroup")),
            text(t.node("a", "AXStaticText"), "still here"),
        ],
    );
    assert_eq!(walk(&root, &roomy(), None).text, "still here");
}
