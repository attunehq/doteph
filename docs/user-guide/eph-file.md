---
title: "The .eph File"
summary: "The complete file format: variables, services, every property, roles, and interpolation."
order: 3
---

# The `.eph` File

The `.eph` file is the entire configuration for a workspace (plus optional
[platform overrides](#platform-overrides) such as `.eph.windows` and an optional,
uncommitted [`.eph.local`](#local-overrides-ephlocal) override). It extends `.env`
syntax with INI-style `[sections]` for services; a plain `.env` file is already
a valid `.eph` file, and you add services on top. This page is the complete
format. If you have not read [Core Concepts](concepts.md), start there: this
page tells you *what* you can write, that one tells you what it means.

## Anatomy

```ini
# A top-level environment variable (exported by `eph env`)
APP_ENV=development

# A service definition
[postgres]
image=postgres:16-alpine
start=auto
port=5432
env.POSTGRES_USER=dev

# A top-level variable after a service section goes in [env]
[env]
DATABASE_URL=postgres://dev@localhost:${postgres.port}/app
```

There are exactly two kinds of content:

- **Top-level environment variables**: `KEY=VALUE` lines above the first
  section, or inside an `[env]` section. These are what `eph env` prints for
  your shell.
- **Service sections**: a `[name]` header followed by `property=value` lines.
  These define what `eph up` starts.

Top-level variables can also come from an existing `.env` file through an
[`env-file=`](#importing-a-env-file-env-file) line.

## Syntax rules

- One directive per line.
- `key=value` splits on the **first** `=`. Both sides are trimmed of
  surrounding whitespace.
- A value may be wrapped in one matching pair of `'single'` or `"double"`
  quotes, which are stripped. The pair is only stripped when it is
  unambiguous: the value is at least two characters, starts and ends with the
  same quote, and that quote does not occur again in between. `"a" and "b"` is
  left exactly as written rather than mangled to `a" and "b`. Quotes are only
  needed to preserve leading or trailing spaces; they are otherwise optional.
- A leading UTF-8 byte-order mark (some Windows editors add one automatically)
  is ignored.
- Within a section, property order does not matter, and interpolation refers
  to services by name, so a service can be referenced from anywhere in the
  file. **Sections do not end at blank lines or comments**: once a
  `[section]` opens, every following line belongs to it until the next
  `[section]`, `[env]`, or `[roles_order]` header. A bare top-level variable
  therefore cannot follow a service section directly; see
  [Where to put top-level variables](#where-to-put-top-level-variables).

### Comments

A comment is a line whose first non-whitespace character is `#`:

```ini
# This is a comment.
image=postgres:16-alpine
```

**Comments must be on their own line.** There are no inline or trailing
comments; a `#` after a value becomes part of the value:

```ini
port=5432            # WRONG: the value is "5432            # WRONG..." and
                     # fails to parse as a port number
```

Write it as:

```ini
# the database port
port=5432
```

## Environment variables

A top-level environment variable is a bare `KEY=VALUE` line, written either
above the first section or inside an `[env]` section:

```ini
APP_ENV=development
DEBUG=true
LOG_LEVEL=info
```

These are the variables `eph env` emits for your shell to load. They may
contain `${service.property}` references (see [Interpolation](#interpolation)).

> Do not confuse these with `env.KEY=` *inside* a service section. Top-level
> variables are emitted by `eph env`; `env.KEY=` configures that service's
> container, Compose invocation, or host process. They are separate namespaces.

A top-level variable name must be a valid shell identifier:
`^[A-Za-z_][A-Za-z0-9_]*$` (letters, digits, and underscores, not starting
with a digit). Anything else would break the `export NAME=...` line `eph env`
emits. The top-of-file block and every `[env]` section share one namespace, so
declaring the same name twice anywhere is a duplicate-variable error, even
across the two forms.

### Where to put top-level variables

Sections do not end at blank lines, so once you are inside `[postgres]`, a
bare `KEY=VALUE` line is ambiguous: is it a new service property, or a
variable meant for your shell? The parser does not guess. A bare top-level
variable is legal in exactly two places:

- **Above the first section.** Nothing has opened yet, so every `KEY=VALUE`
  line is a top-level variable.
- **Inside an `[env]` section.** `[env]` is a reserved section name, never a
  service: every line inside it is a top-level variable, exactly like the
  top-of-file block. `[env]` may appear more than once; each occurrence
  switches back into variable context, so you can group a service's variables
  near its own section:

  ```ini
  [postgres]
  image=postgres:16-alpine
  start=auto
  port=5432

  [env]
  DATABASE_URL=postgres://dev@localhost:${postgres.port}/app

  [redis]
  image=redis:7-alpine
  start=auto
  port=6379

  [env]
  REDIS_URL=redis://localhost:${redis.port}
  ```

A bare `KEY=VALUE` written directly after a service section, with no `[env]`,
is a **hard parse error**. The diagnostic names the open service and directs
you to either prefix the key with `env.` for that service's runtime or move the
variable into an `[env]` section (or above the first section) for `eph env`.

The conventional layout is variables first, then services, then a trailing
`[env]` section for anything that needs to reference a service:

```ini
APP_ENV=development

[postgres]
image=postgres:16-alpine
start=auto
port=5432

[env]
DATABASE_URL=postgres://dev@localhost:${postgres.port}/app
```

A misspelled `[env]` (`[envs]`, `[vars]`, `[variables]`, `[environment]`) is
rejected with a hint pointing at `[env]` rather than being treated as an
unknown, unclassified service.

### Importing a `.env` file: `env-file=`

If the project already keeps settings in a `.env` file that the app loads on
its own, import it rather than copying its variables into `.eph`:

```ini
env-file=.env

[postgres]
image=postgres:16-alpine
start=auto
port=5432

[env]
DATABASE_URL=postgres://dev@localhost:${postgres.port}/app
```

Everything that receives top-level variables gets the imported ones too:
`eph env`, `eph run`, lifecycle hooks, and `run=` services.

- `env-file=` goes where top-level variables go: above the first section or in
  an `[env]` section. It may repeat to import several files.
- The path is relative to the directory holding `.eph`, whatever directory you
  run eph from.
- The file must exist. A missing file is an error naming the `env-file=` line
  and the path it resolved to. A gitignored file (`.env.local`, a secrets file)
  does not exist on a fresh clone or in CI, so import it from
  [`.eph.local`](#local-overrides-ephlocal) rather than the committed `.eph`.
- `env-file` is not a legal variable name, so it never collides with a
  variable. An eph release older than this feature rejects the line instead of
  silently ignoring the file.

**Precedence.** An imported file is a layer beneath the file that imports it.
The importing file's own variables win over its imports, and a later
`env-file=` wins over an earlier one. That lets a committed `.env` keep
`DATABASE_URL=postgres://localhost:5432/dev` for people who do not use eph,
while `.eph`'s `DATABASE_URL` with the assigned port wins for those who do.
Together with [platform overrides](#platform-overrides) and `.eph.local`, the
full order, lowest precedence first, is:

1. the env files `.eph` imports, in order;
2. `.eph`;
3. for each of this host's platform overrides, the env files it imports, then
   the override itself;
4. the env files `.eph.local` imports, in order;
5. `.eph.local`.

Declaring the same variable twice *within* one file, including within one env
file, is still an error, because dotenv loaders disagree about which
occurrence wins.

**What an env file may contain.** The same lines as the top-of-file block of a
`.eph`: `KEY=VALUE` variables with the same name rules, quoting, and
`${service.property}` interpolation, plus comments and blank lines. A leading
`export ` is accepted, since many `.env` files use it. Sections and nested
`env-file=` lines are errors.

An env file usually has a second reader, the app's own dotenv library, and
the two must agree on every value. eph's value rules are simpler than any
dotenv dialect, so where a loader would read a line differently, eph rejects
it instead of silently disagreeing:

| Rejected in an env file | Why | Write instead |
|-------------------------|-----|---------------|
| `KEY=value # note` | Loaders strip ` # note` as a comment; eph would keep it | the comment on its own line, or `KEY="value # note"` |
| `KEY="first` ... `last"` | Multi-line values are not supported | one line per value |
| `KEY="value" # note` | Text after the closing quote | the comment on its own line |
| `KEY="C:\path"` | Loaders disagree on escapes such as `\n` in double quotes | `KEY='C:\path'` (single quotes are literal) |
| `KEY=${OTHER}/sub` | Some loaders expand other variables; eph interpolates only `${service.property}` | the full value, or `$${` for a literal `${` |

## Service sections

A service is a `[bracketed]` section followed by its properties:

```ini
[redis]
image=redis:7-alpine
start=auto
port=6379
healthcheck=redis-cli ping
```

Every service **must declare a source**: `image`, `dockerfile`, `compose`, or
`run`. A section with no source is rejected at parse time, by `eph check` and
before any `eph up`:

```
service 'redis' has no source defined (set one of image/dockerfile/compose/run)
```

Declare exactly one source. A section that declares a second one, whether the
same key twice (`image=` twice) or two different keys (`image=` and `run=`),
is a parse error naming the service and line. The four sources are covered in
depth in [Defining Services](services.md).

Service names must match `^[a-z][a-z0-9-]*$`: lowercase letters, digits, and
hyphens, starting with a letter. The rule is strict because a service name
becomes three other things: a container name, the `service` half of a
`${service.property}` reference (a `.` would split at the wrong place), and
the `EPH_<NAME>_*` metadata variables (allowing both `-` and `_` would let
`auth-db` and `auth_db` collide once both are upper-cased). `[My-Service]`,
`[auth_db]`, and `[1db]` are all rejected.

Reopening a section name later in the file (`[db]` ... `[db]` again) is a
parse error naming both line numbers; sections are never silently merged.

Environment variable names must match `^[A-Za-z_][A-Za-z0-9_]*$`. Names that
start with `EPH_`, in any letter case, are reserved for eph's workspace and
service metadata and are rejected in top-level variables, `[env]`, and
`env.<KEY>=` properties.

### Service properties

| Property | Repeatable | Description |
|----------|:----------:|-------------|
| `image=` | no | Docker image to pull and run. |
| `dockerfile=` | no | Path to a Dockerfile to build (relative to the workspace). |
| `context=` | no | Build context for `dockerfile=` (defaults to the Dockerfile's directory). Illegal with every other source. |
| `compose=` | no | Path to a Docker Compose file to delegate to. |
| `run=` | no | Shell command for a non-Docker service. |
| `start=` | no | `auto` or `manual`: whether bare `eph up` and `eph dev` start this service. Omitting it means `auto`; write it anyway so readers never have to know the default. See [Starting only when named](#starting-only-when-named-start). |
| `role=` | no | The role (tier) this service belongs to; a free-form name you choose, such as `dep` or `app`. See [Roles and ordering](#roles-and-ordering). |
| `command=` | no | Override the container's default command. Only legal for `image=`/`dockerfile=` services: a `run=` service's command *is* its `run=` value, and a compose service's command lives in the compose file, so `command=` there is a parse error. |
| `port=` | no (one per service) | A container port to publish on a random host port. For `run=` services, `port=auto` makes eph allocate the port (see [Running Your App](run-your-app.md#portauto)). Illegal on `compose=` services; use `expose.<name>=` there instead. |
| `port.<name>=` | one per distinct name | A **named** port, for multi-port services. `port.<name>=auto` is allowed for `run=` services. Same restrictions as `port=`. |
| `env.<KEY>=` | one per distinct key | An environment variable passed to the service runtime. For Compose it is exported to the Compose CLI, for both `eph up` and `eph logs`; for `run=` it is injected into the host process. |
| `volume=` | yes | A volume mount: `name:/path` (named) or `./host:/path` (bind). Only legal for `image=` and `dockerfile=` services. |
| `healthcheck=` | no | Command that must succeed before the service counts as ready. |
| `ready-timeout=` | no | Non-zero seconds to wait for the `healthcheck` (default 30; 60 for compose). Requires `healthcheck=`. |
| `pre-start=` | yes | Hook run before the service is created. |
| `post-start=` | yes | Hook run after every service in the `up` is healthy. |
| `pre-stop=` | yes | Hook run before the service is stopped. |
| `post-stop=` | yes | Hook run after the service has stopped. |
| `pre-clean=` | yes | Hook run before the service is fully cleaned. Only runs for `eph clean`. |
| `post-clean=` | yes | Hook run after the service and its managed volumes have been removed. Only runs for `eph clean`. |
| `expose.<alias>=` | one per distinct alias | For `compose=`: expose `<compose-service>:<container-port>` for interpolation. The short form `<container-port>` targets the Compose service named by the alias. Illegal on every other source. |

"Repeatable" means the property can appear multiple times and every value is
kept; several `post-start=` lines run in order. Every non-repeatable property
is single-valued: a second occurrence (even of a differently-named
`port.<name>=` that repeats an already-used name) is a parse error naming the
property, service, and line. Hooks and `volume=` are the only properties
designed to repeat and accumulate.

An unknown property, of any case, is a parse error listing every known
property name. There is no reclassification: a stray `HEALTHCHECK=...` inside
a section is rejected with a hint to write `env.HEALTHCHECK=...` (to set it in
the container) or move it into `[env]` (to export it from your shell), the
same distinction as the [top-level-variable rule](#where-to-put-top-level-variables)
above.

Every property except `env.<KEY>=` rejects an empty value: `image=`,
`volume=`, `healthcheck=`, `post-start=`, and the rest are parse errors with
nothing after the `=`. `env.<KEY>=` alone stays legal, since setting a
container variable to the empty string is a real thing to want.

## Ports

`port=` publishes a single container port:

```ini
[redis]
image=redis:7-alpine
start=auto
port=6379
```

`port.<name>=` declares named ports for services that expose more than one:

```ini
[minio]
image=minio/minio
start=auto
port.api=9000
port.console=9001
command=server /data --console-address ":9001"
```

Port names follow the same rule as service names (`^[a-z][a-z0-9-]*$`): they
become part of `${service.port.<name>}` interpolation and the
`EPH_<SERVICE>_PORT_<NAME>` metadata variable.

Reference them as `${minio.port.api}` and `${minio.port.console}`. A service
with exactly one port may use `${service.port}`, whether that port was declared
as `port=` or `port.<name>=`. A bare `${service.port}` is a parse error when the
service exposes zero or multiple ports; use a named reference for multi-port
services.

`port=` and `port.<name>=` are only for services eph itself publishes:
`image=`, `dockerfile=`, and `run=`. On a `compose=` service they are a parse
error; declare `expose.<name>=` instead (see
[Defining Services](services.md#compose-delegate-to-docker-compose)).

## Volumes

`volume=` accepts two forms, distinguished by the shape of the host part:

Volumes are supported only for `image=` and `dockerfile=` services. Compose
volumes belong in the Compose file, and host processes use ordinary paths.

- **Named volume**: a bare name that does not look like a path. Docker manages
  it, and `eph` prefixes it per workspace (`eph-<short_id>-<service>-<name>`).
  It survives `down` and `down --rm` and is removed by `clean`.

  ```ini
  volume=pgdata:/var/lib/postgresql/data
  ```

- **Bind mount**: a path on your machine. Relative paths (starting with `.`)
  resolve from the workspace root. `eph` never deletes bind mounts. The host
  part counts as a path when it starts with `.` or `/`, or, on Windows, when it
  is a drive-letter path (`C:\...` or `C:/...`) or a UNC path
  (`\\server\share\...`).

  ```ini
  volume=./seed:/docker-entrypoint-initdb.d
  volume=/absolute/host/path:/data
  volume=C:\Users\me\data:/data
  ```

## Health checks and timeouts

`healthcheck=` makes `eph up` wait until a command succeeds before reporting
the service as started (and before any `post-start` hooks run):

```ini
[postgres]
image=postgres:16-alpine
start=auto
healthcheck=pg_isready -U dev
ready-timeout=30
```

Where the command runs depends on the service type, and this matters:

- For **`image` and `dockerfile`** services, the command runs **inside the
  container** via `docker exec`, split on whitespace. It is **not** run through
  a shell, so pipes, `&&`, redirects, `$VAR` expansion, and quoted arguments
  containing spaces do **not** work. Use one simple command:
  `pg_isready -U dev`, `redis-cli ping`.
- For **`run`** and **`compose`** services, the command runs on the **host**
  through the platform shell (`sh -c` on Unix, `cmd /C` on Windows), so full
  shell syntax is available in that platform's dialect.

If you omit `healthcheck`, `eph` waits a fixed 500 ms and assumes the service
is ready. `ready-timeout` defaults to 30 seconds, or 60 for compose services.
`ready-timeout=0` and a timeout without a health check are parse errors.

## Lifecycle hooks

Six hooks bracket a service's life and full reset. This section is the authoritative
reference for how they behave.

| Hook | Runs | Typical use |
|------|------|-------------|
| `pre-start=` | before the service is created | codegen, a generated config the service reads |
| `post-start=` | after every service in the `up` is healthy | migrations, seeding |
| `pre-stop=` | before the service stops | backup, drain |
| `post-stop=` | after the service has stopped | cleanup eph cannot do itself |
| `pre-clean=` | before clean starts the service's teardown | export data before a destructive reset |
| `post-clean=` | after the service and its managed volumes are removed | rebuild local state after a reset |

All six run on the host through the platform shell (`sh -c` on Unix, `cmd /C`
on Windows), in the workspace root. Each is repeatable, and repeated hooks run
in order:

```ini
[api]
run=./bin/server
start=auto
port=auto
# Codegen the server needs to compile, before it boots.
pre-start=go generate ./...
post-start=./scripts/seed.sh
pre-stop=./scripts/drain.sh
# Tear down a scratch bucket eph never created and cannot clean up.
post-stop=./scripts/drop-scratch-bucket.sh
pre-clean=./scripts/export-before-reset.sh
post-clean=./scripts/reinitialize-local-state.sh

[postgres]
image=postgres:16-alpine
start=auto
env.POSTGRES_USER=dev
healthcheck=pg_isready -U dev
post-start=psql "$DATABASE_URL" -f schema.sql
pre-stop=./scripts/backup.sh

[env]
DATABASE_URL=postgres://dev@localhost:${postgres.port}/app
```

### Hook environment

Hooks run with eph's resolved environment injected, layered in this order
(later entries win where names collide):

1. The resolved top-level `.eph` variables: what `eph env` prints, with
   `${service.port}` filled in. `$DATABASE_URL` in the example above is already
   set; no `eval` needed. One difference during `eph up`: a hook also sees the
   reserved ports of the `run=` services being started, which `eph env` (a
   separate invocation resolving against *running* services) cannot show until
   they are up.
2. `EPH_*` metadata variables: `EPH_WORKSPACE_ID`, `EPH_WORKSPACE_ROOT`, and
   `EPH_CONTAINER_PREFIX`, plus per service `EPH_<SERVICE>_HOST`,
   `EPH_<SERVICE>_PORT`, `EPH_<SERVICE>_PORT_<NAME>` (for named ports), and
   `EPH_<SERVICE>_CONTAINER`. Service names are upper-cased with `-` replaced
   by `_`, so `auth-db` becomes `EPH_AUTH_DB_PORT`.
3. The owning service's own `env.X=` values.

Clean hooks reuse the last ports eph assigned before `down`, so an
already-stopped service sees the same resolved URLs it had while running. If a
referenced service has never had a port assignment, clean reports the unresolved
reference before launching the hook.

The same environment is available outside hooks via
[`eph run`](command-reference.md#eph-run-cmd), which runs an arbitrary command
with these variables set.

### Startup hooks: `pre-start` and `post-start`

- **Both run on every `eph up`**, for every service, whether its container was
  freshly created or an existing one was restarted. Write them to be
  idempotent: a migration that no-ops when applied, an
  `INSERT ... ON CONFLICT` seed. For one-off or destructive work, use
  [`eph run`](command-reference.md#eph-run-cmd) instead of a hook.
- **`pre-start` runs before its service exists**, but with the ports of the
  `run=` services this `eph up` is starting already decided: eph reserves a
  managed app's port before any hook runs, so a variable derived from the app's
  own port (`APP_URL=http://localhost:${api.port}`) resolves even in the app's
  own `pre-start`. It also sees any service already up at that point: within a
  single `eph up`, backing services start before `run=` apps (or in role
  order), so an app's `pre-start` can reach the database's assigned port. The
  one thing it cannot reference is a container port Docker has not assigned
  yet, i.e. an `image=`/`dockerfile=`/`compose=` service later in the start
  order (its own included).
- **`post-start` hooks run in a second phase**, only after **every** service in
  the `up` is healthy. A `post-start` hook can therefore reference any
  service's assigned port, for example a migration whose `DATABASE_URL`
  interpolates `${postgres.port}`.
- **A failure aborts the `up`.** A failing `pre-start` aborts before its
  service starts; a failing `post-start` aborts the `up` at that point.

### Teardown hooks: `pre-stop` and `post-stop`

- **A failing `pre-stop` leaves the service running** and aborts the `down` or
  `clean`, so a backup or drain that fails is never silently skipped. Fix the
  hook and retry.
- **`post-stop` runs after the service has stopped**, for cleanup eph cannot do
  itself. It sees the same pre-teardown environment as `pre-stop`, so it can
  still reference the now-stopped service's port. A failing `post-stop` aborts
  the rest of the teardown, but its own service is already stopped, so a later
  `eph down` will not re-run it; fix the cleanup and run it by hand.

### Clean hooks: `pre-clean` and `post-clean`

- **They run only for `eph clean`.** `eph down`, including `eph down --rm`,
  never runs them. They run for every declared service even if that service is
  already stopped, because clean can still remove its container, volumes, and
  persisted state.
- **`pre-clean` runs before the service's teardown hooks.** A live service
  therefore follows `pre-clean`, `pre-stop`, stop and removal, `post-stop`,
  managed-volume removal, then `post-clean`. A failing `pre-clean` aborts before
  the service is stopped or its volumes are deleted.
- **`post-clean` runs after the service and its managed named volumes are
  removed.** A failure aborts the rest of clean, but resources already removed
  stay removed. Re-running `eph clean` runs the clean hooks again, including for
  an already-stopped service.
- **An unresolvable environment skips the hook.** If a clean hook's environment
  references a service that never got a port, clean warns that the hook was
  skipped and continues with the rest of the reset, as system prune does.

### Skipping hooks

`--skip-hooks` on `eph up` skips `pre-start` and `post-start`; on `eph down`
it skips `pre-stop` and `post-stop`; on `eph clean` it skips the stop hooks and
the clean-specific hooks. It is the escape hatch for a broken hook that is
wedging startup or teardown.

### Hooks during system prune

`eph system prune` runs teardown hooks for each selected workspace. It reads a
valid current `.eph` (merged with any `.eph.local`) when one is available and
otherwise uses the last teardown snapshot saved by `up`, `down`, `clean`, or
`dev`, even if that command used `--skip-hooks`. A valid current configuration
is authoritative, including when hooks were removed from it.

A live service follows `pre-clean`, `pre-stop`, stop, and `post-stop`. A service
that is already stopped skips both stop hooks. Every snapshotted service runs
`pre-clean`, namespace cleanup removes the workspace resources, then
`post-clean` runs. Hooks keep the pre-teardown port environment. If the worktree
is gone, they run from the workspace state directory and
`EPH_WORKSPACE_ROOT` remains the recorded path.

Prune treats every hook as best effort: a spawn error, unresolved variable, or
non-zero exit is reported as a warning with stdout and stderr, and the remaining
hooks and resources continue. Resource removal errors still fail prune.
The preview never executes hooks, and system prune has no `--skip-hooks` flag.

## Roles and ordering

A `role=` tags a service with a tier, and `roles_order` declares the dependency
graph over those tiers. The usual split is a `dep` tier of backing services
(databases, caches, queues) that must be up before the `app` tier can talk to
them. Naming the tiers also makes them addressable: `eph up --role dep`
prewarms the backing services without starting the app. The model is in
[Core Concepts](concepts.md#dependency-services-vs-the-app).

```ini
roles_order=dep,app

[postgres]
image=postgres:16-alpine
start=auto
role=dep
port=5432

[web]
run=npm run dev
start=auto
role=app
port=auto
```

### Implicit ordering and role ordering

A file with no `role=` declarations and no `roles_order` uses **implicit
ordering**. Services start in declaration order with `run=` services deferred
to the end, and teardown reverses that order.

A file uses **role ordering** when any service declares a `role=` or a
`roles_order` appears. Role ordering requires all of the following, checked at
parse time (by `eph check` and before any `eph up`):

- a `roles_order` is present (linear or DAG form);
- every service declares a `role`;
- every service's role is listed in `roles_order`;
- every role in `roles_order` is backed by at least one service;
- every dependency edge names a known role;
- the role graph is acyclic;
- no `start=auto` service's role depends, directly or through other roles, on
  a role holding a `start=manual` service (see
  [Starting only when named](#starting-only-when-named-start)).

A violation is a hard parse error naming the offending service or role, so a
half-specified graph never reaches `eph up`.

### `roles_order`

"Depends on" means "must come up first": if `app` depends on `dep`, then `dep`
starts before `app`, and requesting `app` pulls `dep` in with it. Write the
graph in one of two forms; declaring both is an error.

**Linear form** (a top-level key): a comma-separated chain where each role
depends on the one before it.

```ini
roles_order=dep,app
```

This reads "app depends on dep": `dep` comes up first, then `app`. Extend the
chain (`roles_order=dep,cache,app`) when every tier depends on the whole tier
before it.

**DAG form** (a reserved `[roles_order]` section): one `role=dep1,dep2` line
per role, spelling out each role's dependencies explicitly. A bare `role=`
(empty value) declares a root that depends on nothing. Every role must appear
as a key, roots included:

```ini
[roles_order]
dep=
app=dep
worker=dep
```

Here `app` and `worker` both depend on `dep` but not on each other, so a
`worker` that needs the database but not the app can start without it. Use the
DAG form when a role needs some but not all of the others; use the linear form
for a straight chain.

The `[roles_order]` section may appear anywhere in the file, including before
the services it names. Every line inside it is a role edge (role names are
free-form, so nothing is reinterpreted as an environment variable), so keep
top-level variables outside the section. A misspelled section name
(`[role_order]`, `[roles-order]`, `[roles]`, and similar) is rejected with a
hint pointing at `[roles_order]`.

### Ordering with roles

With roles, the role graph is the single source of truth for order. Bring-up
follows the topological order of the graph (dependencies first), with services
grouped by role and declaration order preserved within a role. Teardown is the
exact reverse.

The implicit "`run=` services start last" heuristic does not apply. A
`run=` service tagged as a dependency role comes up before the app that needs
it, exactly where the graph places it. The role, not the source type, decides
order.

## Starting only when named: `start=`

Every service declares when it starts. `start=auto` puts it in the **default
set**: what a bare `eph up` and `eph dev` bring up. `start=manual` keeps it out;
it starts only when you name it, by service (`eph up smoke`) or by role
(`eph up --role smoke`). Leaving `start=` out means `auto`, but write it on
every service: a reader then sees at a glance which services a bare `eph up`
touches, without knowing the default.

Use `start=manual` for a stack that needs inputs only a script provides (an
image under test, a CI-only credential) or a heavy tier you rarely want. An
image smoke test, kept beside the everyday dev stack:

```ini
[roles_order]
dep=
app=dep
smoke=

[postgres]
image=postgres:16
start=auto
role=dep
port=5432
env.POSTGRES_PASSWORD=dev

[web]
run=python3 -m http.server "$PORT"
start=auto
role=app
port=auto
env.PORT=${web.port}
healthcheck=curl -fsS -o /dev/null http://localhost:${web.port}/

# Only the smoke script starts this, with APP_IMAGE set:
#   APP_IMAGE=myapp:test eph up smoke
[smoke]
compose=smoke/compose.yaml
start=manual
role=smoke
expose.app=app:8080
```

What `start=manual` changes:

- **`eph up`** with no arguments starts the default set only. If every service
  is `start=manual`, it starts nothing and says so.
- **`eph dev`** brings up the default set, plus the foreground app and what it
  depends on. With no SERVICE it picks from the `start=auto` `run=` services
  only, so `eph dev <service>` is how you foreground a manual one.
- **`eph logs`** with no SERVICE leaves out a manual service until it has
  something to show (it was started, or left output behind).
- **`eph status`** lists a stopped manual service as
  `smoke (start=manual)`, and `eph check` marks it and lists the manual services
  apart from the bring-up order.
- **`eph down`, `eph clean`, and `eph system prune`** are unchanged: they work
  from what is recorded as running, so a manual service you started is stopped
  like any other.

In role ordering, naming a service still brings up its dependency roles. So a
`start=auto` service cannot depend on a role holding a `start=manual` service:
bare `eph up` would have to start the manual service anyway, and the flag would
silently do nothing. The parser rejects that file, naming both services. A
manual service may share a role with automatic ones, as long as no automatic
service's role depends on that role, and a manual role may depend on automatic
ones (`smoke=app` is fine).

`start=` merges like any other property, so a `.eph.local` can flip a service
for one checkout (`[smoke]` / `start=auto`).

## Interpolation

Top-level environment variable values, and a service's `env.<KEY>=` values,
may reference other services:

```ini
[postgres]
image=postgres:16-alpine
start=auto
port=5432

[minio]
image=minio/minio
start=auto
port.api=9000

[env]
DATABASE_URL=postgres://localhost:${postgres.port}/db
S3_ENDPOINT=http://localhost:${minio.port.api}
HOST=${postgres.host}
```

| Syntax | Resolves to |
|--------|-------------|
| `${service.port}` | Assigned host port (single-port services) |
| `${service.port.name}` | Named port |
| `${service.host}` | `localhost` |

Two different things happen at two different times:

- **At parse time**, `eph check` (and every other command) validates the
  *shape* of every placeholder in a top-level variable or `env.<KEY>=` value:
  an unterminated `${` is an error, a placeholder that is not the two-part
  `${service.property}` form is an error, and a placeholder naming a service
  that is not defined anywhere in the file is an error. A service defined
  later in the file is fine; the check runs after the whole file is read, so
  forward references work. A literal `${` that is not meant as a placeholder
  is written `$${`, which renders as `${` and is never validated as a
  reference:

  ```ini
  [env]
  TEMPLATE=cost: $${not.a.placeholder}
  ```

- **At runtime**, `eph env`, hooks, `eph run`, and every service's own
  `env.<KEY>=` values resolve each placeholder against **currently running**
  services. This is consistent across every source: an `image=` or
  `dockerfile=` service's `env.<KEY>=` is resolved just before its container is
  created, a `compose=` service's `env.<KEY>=` is resolved into the environment
  `docker compose up` and port discovery run with (so the compose file's own
  `${VAR}` substitution sees it too), and a `run=` service's
  `env.<KEY>=` is resolved into the process it launches. For hooks, `eph run`,
  and every service's own `env.<KEY>=`, every reference must resolve before
  eph launches the hook, command, process, container, or Compose invocation.
  A stopped dependency is an error naming the affected variable and reference.

  Shell output from `eph env` has one extra safety requirement: stale variables
  from an earlier successful evaluation must be cleared. It emits an unset for
  each unresolved variable, appends a shell failure statement, warns on stderr,
  and exits non-zero. JSON output omits unresolved variables and also exits
  non-zero. For example:

  ```
  warning: DATABASE_URL: ${postgres.port} is not resolvable while postgres is not running
  ```

  Run `eph up` and evaluate `eph env` again once the dependency is running.

  Resolved values are host-facing: `${service.port}` is the port Docker
  published on the host's loopback interface, and `${service.host}` is always
  `localhost` as seen **from the host**. That is exactly right for a hook,
  `eph run`, or a `run=` process, all of which execute on the host. It is
  usually the wrong address for one container reaching another: a `postgres`
  container's `env.DATABASE_URL=...${redis.port}` receives a literal
  `localhost:PORT`, but inside that container `localhost` means the container
  itself, not the host, so it will not reach `redis`. Reach a sibling service
  from inside a container through `host.docker.internal` (Docker Desktop) or by
  addressing the sibling on a shared Docker network by its container name and
  **container** port, not through eph's interpolated, host-facing value.

`run=` and hook (`pre-start`/`post-start`/`pre-stop`/`post-stop`/`pre-clean`/`post-clean`) command
strings are shell commands, so `${VAR}` there belongs to the shell rather than
eph. Health checks preserve ordinary shell forms such as `${PORT}` too, while
recognizing, validating, and resolving dotted eph references such as
`${api.port}` before execution.

For a `compose` service, `expose.<alias>=<compose-service>:<container-port>`
resolves as `${service.port.<alias>}`. The short form
`expose.<alias>=<container-port>` targets the Compose service whose name is the
alias. Failure to query that exact mapping from Compose is a startup error.

## Local overrides: `.eph.local`

Some configuration belongs to one developer or one checkout: a fixed port you
want to keep, a local seed directory, a credential, an extra service you only
run while debugging. Put those in an optional `.eph.local` file next to the
`.eph`, and keep the committed `.eph` free of machine-specific values. eph
merges `.eph.local` over `.eph` before validating, interpolating, or planning
anything, and every command (`check`, `up`, `down`, `env`, `run`, `dev`,
`status`, `logs`, `clean`, and `eph system prune`'s hooks) sees the same
merged result.

**Add `.eph.local` to `.gitignore`.** It is meant to stay on your machine, and
it may hold secrets such as real API keys or passwords. eph only reads it.

```gitignore
.eph.local
```

Committed `.eph`:

```ini
[postgres]
image=postgres:16-alpine
start=auto
port=5432

[env]
LOG_LEVEL=info
```

Ignored `.eph.local`:

```ini
[postgres]
port=6543
volume=./local-seed:/docker-entrypoint-initdb.d

[mailpit]
image=axllent/mailpit:latest
start=auto
port=8025

[env]
LOG_LEVEL=debug
```

The effective configuration keeps `postgres`'s `image=`, replaces its `port=`,
adds a `volume=`, adds the `mailpit` service, and replaces `LOG_LEVEL`.

### Merge rules

`.eph.local` uses the same syntax as `.eph`. It is merged key by key:

- **Sections match by name.** A section that exists in both files is merged;
  a section only in `.eph.local` is added as a new service. A new service must
  be complete on its own (it needs a source, like any service).
- **Properties match by key**, and named forms are distinct keys:
  `port.http=` overrides `port.http=`, not `port.admin=` or `port=`, and
  `env.DEBUG=` overrides only `env.DEBUG=`.
- **Top-level variables are one namespace.** A variable matches by name
  whether it sits above the first section or in an `[env]` section, in either
  file.
- **A key in the override replaces the base value**; a key the base does not
  have is added.
- **Repeatable keys are replaced as a whole list.** If `.eph.local` sets
  `volume=` or a lifecycle hook (`pre-start=`, `post-start=`, `pre-stop=`,
  `post-stop=`, `pre-clean=`, `post-clean=`) at all, its lines replace every
  line of that key from `.eph`. If it does not mention the key, the base list
  is kept. To add one hook to an existing list, repeat the base hooks in
  `.eph.local` along with the new one.
- **Order is deterministic.** Replaced keys and sections keep their position
  from `.eph`; new keys and sections are appended in the order `.eph.local`
  declares them. That order is what `eph env` prints and how services without
  roles are started.
- **`[roles_order]` edges match by role**, and a top-level `roles_order=` is
  replaced as a whole. The two forms still cannot be mixed, even across files.
- **`env-file=` imports are never replaced.** Each file's imports apply
  directly beneath that file, so `.eph.local` can add its own (see
  [the precedence order](#importing-a-env-file-env-file)).

There is no way to delete a key or a service from `.eph.local`; it can only
replace and add.

### Validation and precedence

`.eph`, with the env files it imports, must be valid on its own, because it is
what every other checkout (and CI) loads without your override: `.eph.local`
cannot hide an error in it. (With [platform overrides](#platform-overrides),
the rule covers the committed files together: `.eph` merged with this host's
platform files, and their imports, must be valid without `.eph.local`.)
That includes a fresh git worktree of your own repo, since an ignored file is
not copied into new worktrees. So `.eph` cannot hold a placeholder that only
`.eph.local` completes, such as a service with no source or a value that is
only legal once overridden. Give `.eph` a working default and override it
locally; for a value every developer must supply, such as a personal API key,
commit a harmless default (or an empty value) and have the service fail with a
clear message when it is missing.
The merged result is then validated with every rule on this page. An override
may replace a value, but it cannot leave an illegal state behind: setting
`run=` in `.eph.local` for a service whose `.eph` declares `image=` gives that
service two sources, which is an error. Duplicates *within* one file are still
errors. Error messages name the file each value came from:

```
service 'postgres' declares more than one source: `image=` at line 2 of .eph
and `run=` at line 2 of .eph.local; set exactly one of image/dockerfile/compose/run
```

`.eph.local` is read only from the directory that holds the discovered `.eph`.
On its own it does not make a directory a workspace, and an `.eph.local` in a
subdirectory is ignored. When both files exist, `.eph.local` takes precedence.
`eph info` lists the layers it loaded, base first, with each imported env file
listed just above the file that imports it, and `eph check` names the override
and env files it merged.

## Platform overrides

A shared `.eph` sometimes needs different host commands, paths, or settings on
Windows, Linux, and macOS, or on different CPU architectures. Rather than
keeping full copies per platform, commit the differences in optional platform
override files next to the `.eph`. eph merges the ones for the host it is
running on, with the same [merge rules](#merge-rules) as `.eph.local`, before
validating, interpolating, or planning anything.

The file names follow Docker's platform components, `os[/arch[/variant]]`, with
each `/` written as `.`, and use Docker's names: `darwin` for macOS, `amd64`
for x86-64, `arm64` for 64-bit ARM.

| Host | Files eph loads, in order |
| --- | --- |
| Linux, x86-64 | `.eph.linux`, `.eph.linux.amd64` |
| Linux, 64-bit ARM | `.eph.linux`, `.eph.linux.arm64`, `.eph.linux.arm64.v8` |
| macOS, Apple silicon | `.eph.darwin`, `.eph.darwin.arm64`, `.eph.darwin.arm64.v8` |
| macOS, Intel | `.eph.darwin`, `.eph.darwin.amd64` |
| Windows, x86-64 | `.eph.windows`, `.eph.windows.amd64` |

Every level is optional; a missing file is skipped. An OS-wide file holds what
all of that OS's machines share, and narrower files hold what differs by
architecture. A variant file is loaded only when eph knows the variant for
certain: `arm64` is always `v8` (Docker normalizes it the same way), and eph does
not guess one for `amd64`. `eph info` prints the detected platform as `Host
platform: linux/arm64/v8`.

The platform describes the machine running eph, as eph was built for it (an
x86-64 eph under Rosetta on an Apple silicon Mac reports `darwin/amd64`). It does
not come from the Docker daemon, and it does not choose the platform of any
container image; to pin an image's platform, use the image's own tag or digest.

Committed `.eph`:

```ini
[api]
run=./scripts/serve.sh
start=auto
port=auto

[postgres]
image=postgres:16-alpine
start=auto
port=5432
```

Committed `.eph.windows`:

```ini
[api]
run=scripts\serve.cmd
start=auto
```

On Windows, `api` runs `scripts\serve.cmd`; everywhere else it runs
`./scripts/serve.sh`.

### Precedence

From lowest to highest, later files win:

1. `.eph`
2. `.eph.<os>`
3. `.eph.<os>.<arch>`
4. `.eph.<os>.<arch>.<variant>`, when the variant is known
5. `.eph.local`

Platform overrides are committed with the project, so unlike `.eph.local` they
are merged *before* the stack is validated: `.eph` may leave something for them
to fill in, such as a service whose `run=` differs per OS and so lives only in
the platform files. Validation then runs on the merged result for the host. A
`.eph` that only works with a platform file fails on any platform without one,
so give every platform you support its file, or keep a working default in
`.eph`.

Like `.eph.local`, platform files are read only from the directory that holds
the discovered `.eph`, and on their own they do not make a directory a
workspace.

## Complete example

```ini
# =============================================================================
# Services
# =============================================================================

[postgres]
image=postgres:16-alpine
start=auto
port=5432
env.POSTGRES_USER=app
env.POSTGRES_PASSWORD=dev
env.POSTGRES_DB=myapp_dev
volume=pgdata:/var/lib/postgresql/data
healthcheck=pg_isready -U app
post-start=npm run db:migrate
post-start=npm run db:seed

[redis]
image=redis:7-alpine
start=auto
port=6379
healthcheck=redis-cli ping

[minio]
image=minio/minio
start=auto
port.api=9000
port.console=9001
env.MINIO_ROOT_USER=dev
env.MINIO_ROOT_PASSWORD=devdevdev
command=server /data --console-address ":9001"
volume=minio-data:/data

[mailhog]
image=mailhog/mailhog
start=auto
port.smtp=1025
port.web=8025

# =============================================================================
# Environment variables
# =============================================================================

[env]
DATABASE_URL=postgres://app:dev@localhost:${postgres.port}/myapp_dev
REDIS_URL=redis://localhost:${redis.port}
S3_ENDPOINT=http://localhost:${minio.port.api}
S3_ACCESS_KEY=dev
S3_SECRET_KEY=devdevdev
SMTP_HOST=localhost
SMTP_PORT=${mailhog.port.smtp}
MAIL_WEB_UI=http://localhost:${mailhog.port.web}
APP_ENV=development
```

A larger annotated example, including roles and a `run=` app, ships in the
repository as
[`example.eph`](https://github.com/attunehq/doteph/blob/main/example.eph).

## Next

[Defining Services](services.md) goes deep on the four service sources and
gives ready-to-use definitions for common services.
