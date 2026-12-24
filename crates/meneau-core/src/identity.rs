//! Identifiers shared across independent application and platform protocols.
use serde::{Deserialize, Serialize};

macro_rules! identity {
 ($($name:ident => $doc:literal),* $(,)?) => {$(
    #[doc=$doc]
    #[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord,Hash,Serialize,Deserialize)]
    #[serde(transparent)]
    pub struct $name(pub u64);
 )*}
}
identity! {
 DocumentId=>"Application-owned document.",
 PaneId=>"Application-owned dock pane.",
 EditorViewId=>"Independent view of a document.",
 WindowKey=>"Logical window, independent of its native handle.",
 MountId=>"One lifetime of a mounted node.",
 TransactionId=>"Ordered kernel transaction.",
 RegionId=>"An independently projected region.",
 DataVersion=>"Revision declared by the owner of a projected region.",
}
/// Stable identity reported to accessibility clients.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SemanticId(pub std::num::NonZeroU64);
