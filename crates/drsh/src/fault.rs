use serde::{Deserialize, Serialize};

use crate::error::{Error, name};

/// Why the supervisor stopped an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    /// The shell trapped: a bug in it, or in a call it made.
    Shell,
    /// The shell ran out of fuel.
    ShellFuel,
    /// The DreamKernel trapped in a syscall of the line.
    Kernel,
    /// The DreamKernel ran out of fuel in a syscall of the line.
    KernelFuel,
    /// The DreamKernel restarted while the line ran (another line made it
    /// trap).
    Restarted,
}

impl Fault {
    pub(crate) fn error(self) -> Error {
        match self {
            Fault::Shell => Error::whole(
                name::INTERNAL,
                "something went wrong inside the shell; the line was stopped",
            ),
            Fault::ShellFuel => Error::whole(
                name::OUT_OF_FUEL,
                "the line ran out of fuel: the shell did more work than one line may; it was stopped, and nothing of it was saved",
            )
            .help("split the work into smaller lines"),
            Fault::Kernel => Error::whole(
                name::KERNEL_TRAP,
                "the DreamKernel stopped with an error in a system call of this line; Dream went back to the last saved state, and nothing of the line was saved",
            ),
            Fault::KernelFuel => Error::whole(
                name::KERNEL_FUEL,
                "the DreamKernel ran out of fuel in a system call of this line; Dream went back to the last saved state, and nothing of the line was saved",
            ),
            Fault::Restarted => Error::whole(
                name::KERNEL_RESTARTED,
                "the DreamKernel restarted while this line ran; nothing of the line was saved",
            )
            .help("run the line again"),
        }
    }
}
