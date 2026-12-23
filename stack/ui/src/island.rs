//! An island: the interactive part of a page that is otherwise plain HTML.
//!
//! Owns: `Island` and the attributes by which a browser finds it. Never
//! absorbs: what is in the state, or starting the part, which is a
//! renderer's (`ui_web::islands`).
//!
//! In `markup!`, `island: value` makes the tag it stands on the host of
//! the island. The tag keeps its other attributes.

use crate::element::{BuildError, Element, Node};

/// The attribute that names the file with the island's code.
pub const SOURCE: &str = "data-ui-island";
/// The attribute with what the island starts from.
pub const STATE: &str = "data-ui-state";

/// What a page needs to show an island and to start it later.
#[derive(Clone, Debug, PartialEq)]
pub struct Island {
    /// The file with the code.
    pub source: String,
    /// What the code starts from. A visitor can read it.
    pub state: String,
    /// What shows until the code runs.
    pub view: Element,
}

impl Island {
    /// Puts the island on `node`, its host. The code finds the view by its
    /// place, so a host with children of its own is refused.
    pub fn on(self, node: Node) -> Result<Node, BuildError> {
        if !node.children().is_empty() {
            return Err(BuildError::BadIsland(self.source));
        }
        node.attr(SOURCE, &self.source)?.attr(STATE, &self.state)?.child(self.view)
    }
}
