# Docker prune is the one permanent delete

ADR 0002 keeps the tool to the Trash, so any mistake can be undone. Docker
Desktop's disk image is the exception we make (#55). The space inside it is
managed by Docker, so trashing it isn't possible. The only way to free that
space is Docker's own commands, which delete for good. We allow two of them,
and only behind consent that says it is permanent:

- `clean`'s picker lists each **Docker item**, last, when `docker system df
  -v` answers: every unused build cache entry and dangling image, which is
  what `docker builder prune -af && docker image prune -f` deletes. The user
  picks which ones go. They aren't candidates: they are never pre-ticked,
  `a` skips them, and `x` can't exclude them. When any is ticked, the
  confirm dialog says `restore` can't undo it.
- Docker won't delete a build cache entry while another one builds on it,
  and says nothing when it skips one. So the picker ticks and unticks such
  entries together: the ticks are always exactly what goes.
- A separate builder (a running `buildx_buildkit_*` container) has its own
  build cache, which `docker builder prune` never reaches. The picker lists
  it too, and deletes picked entries with `buildctl prune` inside that
  container. The container and its volume stay. `--yes` leaves it out, so
  that `--yes` stays the same as the two Docker commands above.
- With no terminal attached, `--yes` is the consent: `clean --yes` deletes
  every other item, and a run without `--yes` only lists them. `--trash` never
  prunes, so a script written for ADR 0002's promise keeps it.
- Only `docker builder prune` (or `buildctl prune` in a separate builder)
  with a filter naming the picked IDs, then
  `docker image rm` with the picked IDs and no `--force`, run. Both remove
  things a rebuild makes again. The list is read again right before, so an
  image that got a tag or a container since is left alone. Never containers
  or networks, which someone may still want. Never tagged images. Never
  volumes: they can hold database data stored nowhere else, and it can't be
  told apart from a scratch volume.
- If the second command fails, the space the first one freed is still
  reported and recorded, and the run fails.
- When Docker isn't installed or its daemon doesn't answer, there are no
  rows, and one note says so. The group's header always shows, with the
  reason when it is empty.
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
- **`docker system prune --force`.** One command, but it also deletes
  stopped containers and unused networks. Rejected: that is more than a
  disk cleanup should remove.
- **One row that prunes everything.** Simpler, but it hides what goes and
  can't be picked apart. Rejected: every other row names what it removes.
- **Include volumes, or offer `--volumes`.** Frees the most space (on the
  machine where this came up, all of Docker's reclaimable space was
  volumes), but one keystroke could delete a database. Rejected.
