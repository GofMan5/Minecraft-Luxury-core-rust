use crate::Tag;

/// `ListTag`. Vanilla 26.3 allows mixed element types: such a list is written as a compound
/// list with each non-compound element (and each compound that looks like a wrapper) wrapped
/// as `{"": value}`, and unwrapped again on read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListTag(pub Vec<Tag>);

impl ListTag {
    pub fn new() -> Self {
        Self::default()
    }

    /// Element type id written on the wire: the shared id, 0 when empty, 10 when mixed.
    // port: net.minecraft.nbt.ListTag#identifyRawElementType h=322727aa
    pub fn element_type(&self) -> u8 {
        let mut homogenous = 0;
        for t in &self.0 {
            let id = t.id();
            if homogenous == 0 {
                homogenous = id;
            } else if homogenous != id {
                return 10;
            }
        }
        homogenous
    }

    /// `addAndUnwrap`: a `{"": v}` compound becomes `v`.
    // port: net.minecraft.nbt.ListTag#addAndUnwrap h=ca6fe502
    pub fn push_and_unwrap(&mut self, tag: Tag) {
        match tag {
            Tag::Compound(mut c) if c.is_wrapper() => {
                if let Some(v) = c.remove("") {
                    self.0.push(v);
                }
            }
            t => self.0.push(t),
        }
    }
}

impl From<Vec<Tag>> for ListTag {
    fn from(v: Vec<Tag>) -> Self {
        Self(v)
    }
}

impl FromIterator<Tag> for ListTag {
    fn from_iter<I: IntoIterator<Item = Tag>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}
