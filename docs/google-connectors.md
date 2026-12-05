# Gmail and Google Calendar connectors

Cogmint polls Google directly while the desktop app is open. There is no webhook, relay, or telemetry. Each connector targets one Git workspace and creates reviewable, read-only plans in **Settings → Jobs**. Polling never launches an agent or replies to a message or event.

## Set up

1. In [Google Cloud](https://console.cloud.google.com/), enable **Gmail API** and/or **Google Calendar API** for your project.
2. Configure the OAuth consent screen and create an OAuth client of type **Desktop app**. If the app is External and in Testing, add your account as a test user. Google can expire those refresh tokens after seven days.
3. In cogmint, open **Settings → Google Connectors**, choose Gmail or Calendar, and fill in the client ID and secret. Pick a registered Git workspace, configure the poll interval (60–3600 seconds), and select **Authorize in browser**.
4. Sign in and grant the provider's read-only scope. The temporary OAuth callback listens on a random `127.0.0.1` port and uses state validation and PKCE. Gmail requests `gmail.readonly`; Calendar requests `calendar.events.readonly`. Authorize each provider separately if you use both.

## What gets matched

- **Gmail:** optionally enter a Gmail search query (e.g. `from:alerts@example.com is:unread`) and/or a label **ID** (`INBOX` by default; custom label IDs are not display names). Polling watches newly added messages using the mailbox history cursor and applies the configured filters. Setup and expired-history recovery search from the connection or last successful poll time rather than importing the entire mailbox. Only sender and subject are copied into the job, not the body or attachments.
- **Calendar:** use `primary` or enter a calendar ID from Google Calendar's settings. Cogmint checks for timed events starting within the configured lead window and creates one plan per event instance, including recurring instances. It skips cancelled, already-started, and all-day events. Use a lead time comfortably longer than the poll interval. Events that start while cogmint isn't polling are not replayed.

Repeated results do not recreate plans, even if you delete the plan from Jobs. Failed polls back off, honoring Google's `Retry-After` response when present. Use **Refresh status** to see the last successful poll, next attempt, and any errors. You can pause polling or edit the settings without reauthorizing.

Client credentials, refresh tokens, polling state and job metadata are stored in the local cogmint SQLite database; they are not sent to a relay or exposed by settings IPC. Treat that database and its backups as sensitive. Disconnect removes the local connection and polling state but retains existing job plans. To revoke Google's authorization too, remove the OAuth app from [your Google Account connections](https://myaccount.google.com/connections).
