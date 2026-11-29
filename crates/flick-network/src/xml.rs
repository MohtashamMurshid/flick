use reqwest::Url;
use roxmltree::Node;

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

pub(crate) fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| child.has_tag_name(name))
}

pub(crate) fn text(node: Node<'_, '_>) -> Option<String> {
    let value: String = node
        .children()
        .filter(|child| child.is_text())
        .filter_map(|child| child.text())
        .collect();
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

pub(crate) fn field(node: Node<'_, '_>, name: &str) -> Option<String> {
    child(node, name).and_then(text)
}

pub(crate) fn namespaced_child<'a, 'input>(
    node: Node<'a, 'input>,
    namespace: &str,
    name: &str,
) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.has_tag_name((namespace, name)))
}

pub(crate) fn resolve_url(node: Node<'_, '_>, base: &Url, value: &str) -> Option<Url> {
    let bases: Vec<_> = node
        .ancestors()
        .filter_map(|node| node.attribute((XML_NS, "base")))
        .collect();
    let mut url = base.clone();
    for value in bases.into_iter().rev() {
        url = url.join(value).ok()?;
    }
    url.join(value.trim()).ok()
}

pub(crate) fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\r' => escaped.push_str("&#13;"),
            _ => escaped.push(c),
        }
    }
    escaped
}

pub(crate) fn valid_character(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}
