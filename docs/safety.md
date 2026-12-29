# Safety guarantees

These protect users and their hardware. Keep them.

Contents: [Project trust and builds](#project-trust-and-builds) · [Assistants and MCP](#assistants-and-mcp) · [Ports and uploads](#ports-and-uploads) · [Privacy and claims](#privacy-and-claims)

## Project trust and builds

- Opening a project only parses data. Projects opened from elsewhere, changed by
  other programs, or containing libraries with suspicious include paths need the
  user's trust before building.
- Reject path traversal, links that escape and swapped paths. Use argument
  arrays, private staging and process groups that die with the parent.
- Projects created in SiFlux and projects the user has trusted can be built and
  simulated by the user and their assistant. Edits made inside SiFlux, libraries
  added in SiFlux (unless include-path warnings fire) and switching boards keep
  that trust. Opening an untrusted project or changes from other programs ask again.
- The user can let external apps build what was made in SiFlux since it started without
  that question. This is off by default. A project that was opened, changed by another
  program, or has unreviewed library include warnings still needs the user's trust.
- On Linux and Windows, these builds can read only the project, its libraries and
  the tools. Where a system can't limit that, the trust window says so.
- They get no shell, files outside the project or network listeners.

## Assistants and MCP

- Assistants and MCP clients can edit only the open project. The user sees every
  edit and can undo it, and nothing is saved.
- The user sees each build and run, and can stop it at any time. The chat stops by
  itself when the assistant gets the same result again and again. The user can also
  set a limit on tries.
- Provider sign-in stays in the official clients. Never read credentials.

## Ports and uploads

- Never open, reset or flash a port without approval from the person at the desktop.
  An approval counts once, unless they allow more. On doubt or disconnect stop. Never
  retry. One exception: an upload approval for a board with built-in USB covers its
  restart. The upload may go on once, only with the expected device on the same USB port
  within 5 seconds.
- They can allow an assistant to upload the open project to one board. The assistant in
  the chat and each connection of an external app need their own permission. This is off
  by default, and only they can turn it on. It ends when the board disconnects or looks
  different, an upload fails, the app disconnects, another project or board type is
  chosen, or SiFlux closes.
- They can also let every external app upload without a question. This is off by default too,
  and stays on until they turn it off. It covers only the board that they chose in the
  toolbar. SiFlux asks again after an upload failed or was stopped, and if it could not
  check every state of the circuit.
- The assistant can then upload only what was just built from the project. If the board
  has a simulator, the program must have run there without an error. The circuit check
  must show no exceeded limit.
- After an upload it can read what the board prints. Other assistants don't get that. It
  never sends anything to the board, picks a port or erases the chip.
- The user sees each upload and can turn this off at any time.

## Privacy and claims

- Assistants and external apps see the results: compiler messages, serial output and circuit values.
  Passwords, keys and host paths are hidden first.
- Keep secrets and host paths out of exports and of all messages that SiFlux writes.
  Hide passwords and keys in what users send to assistants, unless they turned that
  off, but block nothing.
- Never claim electrical behavior from logs, exit codes, uploads or simulation.
