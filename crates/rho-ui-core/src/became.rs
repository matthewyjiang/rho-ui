//! What became of a save whose answer was lost with its connection, as a
//! read made since tells.

/// What is there now says of a save: `B` is what the next edit starts from
/// or has left to do, `C` why the next save can't go over what is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Became<B, C> {
    /// It holds what was sent.
    Landed(B),
    /// It is as it was before.
    Untouched,
    /// It is something else, or gone.
    Conflict(C),
}
