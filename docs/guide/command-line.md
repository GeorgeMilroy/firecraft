# Command line

`firecraft-cli` is FireCraft without its window: it lists FireCraft's commands and runs them with
JSON parameters. It runs the same commands as the desktop app, on the same saved data, so a
connection you add with one is there in the other.

## Where it is

It is installed with the desktop app:

- **Windows**: `firecraft-cli.exe`, in the folder FireCraft is installed in, or unpacked from the
  portable archive.
- **macOS**: `FireCraft.app/Contents/MacOS/firecraft-cli`, inside the app.

The web app has no command line.

## How to use it

```text
firecraft-cli commands list [--json]
firecraft-cli run <COMMAND_ID> [--params <JSON> | --params-file <PATH>] [--confirm <TEXT>]... [--answer <ANSWER>]
firecraft-cli --version
firecraft-cli --help
```

- `--version` shows the version, the commit, the build date and the platform.
- `--help` works after each command too, as in `firecraft-cli run --help`.

## Listing commands

`firecraft-cli commands list` prints a table with one row per command:

| Column | What it says |
| --- | --- |
| Command | The command's ID, such as `connections.list` |
| Effect | The most a command can do to a project: `local` (changes nothing in a project; it works on what is on this device), `read` (reads from a project or an emulator), `write` (adds or changes data there), `destructive` (can also delete, replace or remove data there) |
| Runs as | How it runs: `call` for every command of this version |
| Title | What it does, in a few words |

`firecraft-cli commands list --json` prints the same commands as JSON, with each one's summary,
whether it asks for a confirmation (`"confirm": "required"`), and the JSON Schema of its parameters
(`params`) and of its result (`result`). Read the schema to learn what a command takes.

## Running a command

`firecraft-cli run <COMMAND_ID>` runs one command and prints its result as JSON on standard
output. Errors go to standard error, as JSON (see [Errors](#errors)).

A Firestore query, a change to documents, `activity.undo` and `firestore.queries.import` print one
line of JSON for each part as it arrives, such as a document, and the result as the last line. If
such a command fails, the lines already printed stay.

```text
firecraft-cli run app.info
firecraft-cli run connections.list
```

### Parameters

A command takes its parameters as one JSON object. Give them in one of three ways:

| Option | Where the parameters come from |
| --- | --- |
| None | `{}` |
| `--params '<JSON>'` | The text on the command line |
| `--params-file <PATH>` | A file |
| `--params-file -` | Standard input |

A file or standard input is read up to 16 MiB. It must be UTF-8; a byte-order mark at the start
is skipped. Windows PowerShell 5.1 writes UTF-16 by default, which FireCraft refuses
(`cli.params.not_utf8`): save the file as UTF-8.

For example, to test a connection whose ID `connections.list` gave you:

```text
firecraft-cli run connections.test --params '{"connection": "<connection id>"}'
```

### Secrets: from a file or standard input only

A parameter that holds a private key, a token or a secret is marked `"x-firecraft-secret": true`
in the command's schema. FireCraft refuses such a parameter in `--params`
(`cli.params.secret_on_command_line`, exit status 2), because other programs of the same user can
read a command line. Put it in a file, or send it on standard input, with `--params-file`.

For example, to add a connection with a service account key, write a parameters file whose `key`
holds the whole text of the key file as a JSON string:

```json
{
  "key": "<the text of the key file, as a JSON string>",
  "name": "Demo",
  "environment": "development",
  "read_only": true
}
```

Then run:

```text
firecraft-cli run connections.add_service_account --params-file params.json
```

The `environment` is one of `production`, `staging`, `development` and `local` (emulators only).
Without it, nothing is tested and nothing is saved. Delete the parameters file afterwards: it
holds the key.

### Confirmations: `--confirm`

Some commands run only with `--confirm` and the exact text they expect: those that delete saved
data, weaken a protection, put another account in a connection, delete or remove data in a project,
read very many documents, or would run the Google Cloud CLI from a location for the first time.
Without it, or with another text, the command is refused (`command.confirmation_required`) and
nothing changes. The refusal gives the expected word or number in `confirm`. For a name, a path or
an ID it says in `confirm_with` which one is meant, such as `connection_name`. When a command
expects several texts, give `--confirm` once for each.

| Command | Text for `--confirm` |
| --- | --- |
| `data.clear` | The kind of data: `settings`, `connections`, `credentials`, `workspace_session`, `saved_queries`, `query_history`, `known_names`, `activity`, `undo_snapshots`, `usage_history`, `saved_views` or `premigration_copy` |
| `data.erase_all` | `erase` |
| `activity.clear` | `activity` |
| `usage.history.clear` | `usage_history` |
| `firestore.history.clear` | The connection's name; without a connection, `query_history` |
| `firestore.history.delete` | The entry's number |
| `firestore.queries.delete` | The saved query's name |
| `firestore.query_folders.delete` | The folder |
| `data_views.delete` | The view's name |
| `settings.set` and `settings.reset`, when a protection gets weaker or a retention setting changes | The setting's key, once for each such setting. The key of a retention setting begins with `retention.` |
| `connections.update`, when it changes the environment tag or read-only, or turns on automatic counts on a Production connection | The connection's name before the change |
| `connections.remove` | The connection's name |
| `connections.remove_credential` | The name of the connection given; for a Google account, its address as FireCraft shows it, or the credential's ID when Google gave no address |
| `connections.set_credential`, when the new credential's principal differs from the old one or is not known | The connection's name |
| `connections.resources.add`, for a bucket or a Realtime Database instance | The bucket's name, or the instance's host |
| `connections.resources.remove` and `connections.read_only_marks.set`, when a read-only mark goes | The resource's name |
| `connections.confirm_gcloud_location` | The program's full path, as FireCraft shows it |
| `connections.google_client.remove` | The client's name |
| `vault.passphrase.remove` | `remove`. Only the web app can have a passphrase: here the command is refused with `vault.unsupported` |

A kind of saved data that this version does not read as it is stored cannot be cleared: the command
is refused with `store.family.refused`, whatever `--confirm` says (see
[Clearing one kind](your-data.md#clearing-one-kind)).

`settings.import` takes its confirmations in its parameter `confirmed`, not in `--confirm`.

Commands that change documents, and `activity.undo`, ask by what they do:

| The change | Text for `--confirm` |
| --- | --- |
| Deletes one document, removes a field from it, or replaces it whole | The document's path, such as `users/abc` |
| Does so to several documents | Their number; on a **Production** connection, the project's ID |
| Writes more than 25 documents on a **Production** connection (`safety.production_confirm_items`) | Their number |
| Undoes a change that was made with another account | The document's path, or the number of documents |
| Cannot be undone because it is over a limit, the saved data is nearly full, or the settings or the earlier version cannot be read | The number of documents, or the project's ID where that is asked; and `not_undoable` as a second text |
| Cannot be undone because `undo.capture` is off | `not_undoable` as a second text, only where another text is asked. Otherwise nothing is asked, and the result says it |

When several rows apply, only the strongest text is asked: the project's ID, then the number, then
the path. `not_undoable` comes beside it.

A value that was pasted or came from a file (`values_from`) counts as a removal when it may replace
another. An undo asks like a removal, unless all it does is put back what the change deleted or
removed.

A command that would read more documents than `safety.large_read_items` allows (1,000 by default)
expects a number not less than the one in the refusal, and then reads no more than that. For a
change, that number is a text of its own, even when it equals the number of documents: give it
twice.

For example:

```text
firecraft-cli run data.clear --params '{"family": "settings"}' --confirm settings
firecraft-cli run connections.remove --params '{"connection": "<connection id>"}' --confirm "Demo"
```

### Decisions answered in the same run

Some steps wait for your decision. The decision lives in the memory of the run that made it, so
the command line answers it in the same run.

- Google sign-in. `connections.add_google` uses an OAuth client already saved, by the app or
  by `connections.google_client.set`. It opens Google's page in your browser and waits for the
  answer, as the desktop app does (see [Google sign-in](google-sign-in.md)). Add `--answer keep`
  or `--answer decline` to keep or decline a new account, or `--answer replace` or
  `--answer keep_held` for an account FireCraft already holds. `connections.grant_scopes` takes
  `--answer` the same way. The output is one JSON document, `{"result": …, "answer": …}`;
  `answer` is `null` when no decision was needed.
- Google Cloud CLI. `connections.confirm_gcloud_location` does it in one run: `--confirm`
  carries the program's full path, and the parameters carry the account you expect, the project
  and the tag. If `gcloud` shows another account, nothing is saved. This adds a connection. One
  that you imported gets its program and its account in the desktop app, with **Confirm the
  location** in its menu.

  ```json
  {
    "location": "<the full path of gcloud>",
    "keep": {
      "account": { "address": "you@example.com" },
      "project_id": "demo-project",
      "environment": "development"
    }
  }
  ```

`--answer` with any other command is refused before anything runs
(`cli.answer.no_decision_to_answer`), and an answer the decision does not offer is refused with
the answers it does offer (`cli.answer.not_offered`).

## What the command line refuses, and why

The command line acts for you, as the window does: it runs every command, including those that
change connections, credentials and settings. It refuses a run when:

- a secret is given in `--params`: other programs could read it on the command line;
- a command that needs a confirmation has no `--confirm`, or the wrong text: nothing is deleted,
  changed or run by accident;
- `--answer` is given to a command that leaves no sign-in decision;
- the desktop app has your saved data open: only one copy of FireCraft changes it at a time. The
  error is `store.unavailable`, with the state `held_elsewhere`. Close the app, or wait, then run
  it again;
- your saved data lies behind a link: `store.unavailable` with the cause `store.location_is_link`;
  see [When saved data cannot be opened](your-data.md#when-saved-data-cannot-be-opened);
- the connection, or the database, is read-only and the command would change its data
  (`safety.read_only`).

The command line writes no log file: a command run from a script leaves nothing in your profile.
It opens your saved data only for a command that needs it; `commands list`, `--version` and
`app.info` open nothing. The first time the command line reads the key of your saved data, your
system may ask you to allow it.

## Exit statuses

| Status | Meaning |
| --- | --- |
| 0 | Success |
| 1 | The command failed, or FireCraft refused it: an unknown command ID, parameters that do not fit the command, a missing confirmation, or the command's own failure |
| 2 | Usage error: the command line is not valid; the `--params` text is not JSON; the parameters file or standard input cannot be read, is longer than 16 MiB or is not UTF-8; a secret was given in `--params`; or `--answer` was misused |
| 70 | Internal error: the program crashed. One JSON error with the code `app.crashed` is printed, never the crash's own message |
| 74 | Output error: standard output or standard error could not be written. A closed pipe, as with `firecraft-cli commands list \| head -1`, is not an error |
| 130 | Interrupted with Ctrl+C. While a command runs, the first Ctrl+C cancels it and the command line ends once it has stopped; a second Ctrl+C ends it at once. Refusing on Google's sign-in page ends with this status too. Some work cannot be stopped once it has begun: see below |

### Ctrl+C when the work cannot be stopped

Two kinds of work go on after the first Ctrl+C once they have begun: a change to your project's data
that was sent, and `data.erase_all`. Standard error says so at once:

```json
{"warning": {"code": "cli.interrupt.command_goes_on", "facts": []}}
```

The command then ends with its result or its error, and with the status of that outcome, 0 or 1, not
130. A second Ctrl+C still ends the command line at once, with 130, and leaves the work where it is:
what became of the change is then not known, and an erasure can be half done. Run `data.erase_all`
again to finish it.

## Errors

An error is printed to standard error as one JSON object:

```json
{"error": {"category": "…", "code": "…", "facts": [{"name": "…", "value": "…"}]}}
```

A command line that is not valid is answered in plain words instead, with exit status 2. The answer
can quote the option or word that FireCraft does not know.

`code` is stable: a script can rely on it. `facts` add what the error names, such as the
confirmation a command expects. An error never holds a secret, a token or data from a project.

Standard output can hold data from a project even when the command fails: when a change is refused
because a document changed meanwhile, both versions of the document are printed there before the
error, and when a document breaks a rule, the rules it breaks. Think of that before you keep the
output of a script.

Requirements: ARC-035, ARC-039, ARC-095, CON-132, PRD-015, SEC-052, SEC-059, SEC-110,
SEC-124, SEC-131.
