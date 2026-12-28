# Docker prune is the one permanent delete

ADR 0002 keeps the tool to the Trash, so any mistake can be undone. Docker
Desktop's disk image is the exception we make (#55). The space inside it is
managed by Docker, so trashing it isn't possible. The only way to free that
space is Docker's own `docker system prune`, which deletes for good. We
allow that one command, and only behind consent that says it is permanent:

- `clean`'s picker shows a **Docker prune** row, last, when `docker system
  df` answers. Its size is what `df` calls reclaimable for images,
  containers, and build cache. The row isn't a candidate. It is never
  pre-ticked, `a` skips it, and `x` can't exclude it. When it is ticked,
  the confirm dialog gives it its own line saying `restore` can't undo it.
- With no terminal attached, `--yes` is the consent: `clean --yes` prunes,
  and a run without `--yes` only says what a prune would free. `--trash`
  never prunes, so a script written for ADR 0002's promise keeps it.
- Only `docker system prune --force` runs. Never `--volumes`: volumes can
  hold database data stored nowhere else, and it can't be told apart from
  a scratch volume. Never `--all`, which also removes unused images that
  someone may still want.
- When Docker isn't installed or its daemon doesn't answer, there is no
  row, and one note says so.
- The history records each prune (`docker_prune`, `freed`, `time`), and
  `restore` never offers it.

Other programs' own clean commands (`brew cleanup`, `uv cache clean`,
`tmutil deletelocalsnapshots`) stay ruled out: each has a folder the tool
can trash instead, or macOS frees the space on its own.

## Considered Options

- **Read-only: show `docker system df` and the command to run.** Keeps
  ADR 0002 whole, but leaves the user to switch tools for the one item that
  is often the largest on a developer's Mac.
- **A separate `docker-prune` command.** Keeps `clean` trash-only, but
  splits one cleanup into two tools' worth of steps. Rejected: the user
  wants one picker.
- **Include volumes, or offer `--volumes`.** Frees the most space (on the
  machine where this came up, all of Docker's reclaimable space was
  volumes), but one keystroke could delete a database. Rejected.
