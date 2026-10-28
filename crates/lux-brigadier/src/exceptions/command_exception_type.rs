//! port: com.mojang.brigadier.exceptions.CommandExceptionType @1.3.11

/// Marker for exception types. Java compares `getType()` by reference; here the identity is the
/// address of the type value, so exception types must live in `static`s (a `const` would be a
/// fresh value at every use and never compare equal).
pub trait CommandExceptionType {
    fn id(&self) -> CommandExceptionTypeId {
        CommandExceptionTypeId(std::ptr::from_ref(self).cast::<()>() as usize)
    }
}

/// Reference identity of a [`CommandExceptionType`] (`e.getType() == SOME_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommandExceptionTypeId(usize);
