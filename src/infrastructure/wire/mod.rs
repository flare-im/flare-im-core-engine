//! Wire ↔ 领域的转换（coding M1/M2）：`flare_proto` 的非共享内核类型只在这里换成领域模型，
//! domain 与 application 只见转换后的类型。

mod conversation;
pub(crate) mod notification;
mod sync;
