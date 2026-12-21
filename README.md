# Mail

A classic mail client for Luna: IMAP folders, message list, preview with reply
and forward, SMTP sending with attachments, search and
new-mail notifications. Supports multiple accounts and a demo mode without an account.
Configuration: `~/.config/luna/email.conf` (`0600`); the password can also be provided
via `LUNA_EMAIL_PASSWORD`. Application settings (signature, notifications, remote images,
folder overrides and background check interval) live in `~/.config/luna/email-prefs.conf`.

## Building and running

```sh
cargo build --release --locked
cargo run --locked
cargo run --locked --bin preview   # previews into docs/images
luna-email --to ala@example.org --subject Temat --body Tresc
luna-email 'mailto:ala@example.org?subject=Temat&body=Tresc'
```

Requires the Selene compositor. `cargo` fetches libLuna from the repository
https://github.com/LunaDesktop/libLuna (in the Luna monorepo these are paths `../libluna`).
More: `docs/email.md` in the Luna monorepo.

## Demo data / distribution overrides

Demo messages (the no-account mode) come from a built-in `data/demo.conf` that is updated
with LunaDesktop. A distribution can override selected keys without rebuilding the app:

1. `$LUNA_EMAIL_DEMO` (explicit file)
2. `~/.local/share/luna/email/demo.conf` (user)
3. `/etc/luna/email-demo.conf` (system/distro; survives app updates)
4. `/usr/local/share/luna/email/demo.conf`
5. `/usr/share/luna/email/demo.conf`

Only provided keys are overridden; missing keys fall back to the built-in set. Keys are
`<message-id>.<field>` (`from_name`, `from_addr`, `subject`, `body`; `demo-1`…`demo-7`,
`sent-1`, `sent-2`, `trash-1`, `arch-1`) plus `me.name` / `me.addr`. Use `\n` for newlines
in bodies. Example:

```ini
# /etc/luna/email-demo.conf
demo-2.from_name = Gamindese
demo-2.from_addr = gamindese@example.org
demo-1.from_name = Zespół Mojej Dystrybucji
demo-1.body = Cześć!\n\nTo nasze wydanie.\n\n— Zespół
demo-3.body = Treść wiadomości testowej
```

`apps/email/data/demo.conf` is the full reference with every built-in key.

## Screenshots

![Mail inbox](../../docs/images/email-inbox.png)

![Compose message](../../docs/images/email-compose.png)

![Application settings](../../docs/images/email-prefs.png)

![Accounts](../../docs/images/email-accounts.png)

![Problem report](../../docs/images/email-report.png)
