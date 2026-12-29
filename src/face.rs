//! Выражения мордашки.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    /// Покой: круглые глаза и мягкая улыбка.
    Smile,
    /// Радость от новой новости: закрытые глаза и открытая улыбка.
    Happy,
    /// Сон: закрытые глаза, ровный рот и «z Z».
    Sleeping,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mood {
    Calm,
    Happy,
}
