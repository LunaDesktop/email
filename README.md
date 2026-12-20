# Luna Mail

A classic mail client for Luna: IMAP folders, message list, preview with reply
and forward, SMTP sending with attachments, search and
new-mail notifications. Supports multiple accounts and a demo mode without an account.
Configuration: `~/.config/luna/email.conf` (`0600`); the password can also be provided
via `LUNA_EMAIL_PASSWORD`.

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

## Screenshots

![Luna Mail inbox](../../docs/images/email-inbox.png)

![Compose message](../../docs/images/email-compose.png)

![Accounts](../../docs/images/email-accounts.png)

![Problem report](../../docs/images/email-report.png)
