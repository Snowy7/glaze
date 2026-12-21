# Discord for Glaze

Add **Discord · Home** for the combined view, **Discord · Chats** for conversations or **Discord · Call** for voice. With Windows notification access enabled for Glaze, the first two show the latest retained Discord notification per sender. Dismiss a card and its previous card can reappear. Hidden text stays hidden. A Windows card opens Discord's home because the notification topic supplies no Discord channel ID.

## Connect your own application

1. Create an application in the [Discord Developer Portal](https://discord.com/developers/applications). Use your application's own numeric ID. Enable **Public Client** under OAuth2 so refresh works without a client secret. Register `http://localhost` as the redirect URI, exactly as written. The code comes back over IPC. There is no local HTTP server.
2. Add development accounts as testers for the application and have them accept their invitations. [Discord's RPC restrictions](https://docs.discord.com/developers/topics/rpc#restrictions) allow up to 50 testers during development. A tester invitation does not guarantee access to every scope.
3. Request partner approval for the restricted scopes through your Discord account representative before distribution. Explain the exact voice controls, message display and notifications you need. If Discord refuses the grant, Windows notifications still work.
4. Set **Discord application ID** in the widget settings. To supply the ID for a distribution instead, set `$env:GLAZE_DISCORD_APP_ID = 'YOUR_NUMERIC_ID'` before compiling the Discord WASM guest. A nonempty build value takes precedence. No application secret is needed.
5. Open desktop Discord, choose **Connect Discord** and review the consent prompt. Select a chat to switch channels. Click the pin to add a conversation, or the filled pin on its portrait to remove it. Unpin and pin again to move it to the end. The dot marks new incoming activity in this session and clears when you open that chat here. It is local to Glaze. Use the microphone, headphones and hang-up controls to mute, deafen or leave a call.

## What the connection can see

[Discord RPC](https://docs.discord.com/developers/topics/rpc) uses the Windows `discord-ipc-0` pipe here. The guest sends a v1 handshake, then [AUTHORIZE](https://docs.discord.com/developers/topics/rpc#authorize) with an S256 PKCE challenge, exchanges the code and verifier at Discord's token endpoint, and sends AUTHENTICATE. [OAuth2](https://docs.discord.com/developers/topics/oauth2) documents secretless S256 exchange and the public-client requirement for secretless refresh.

| Scope | Purpose |
| --- | --- |
| `identify` | Separate each signed-in account's local pins and recent channel IDs. |
| `rpc` | Approved partner access to the local client, including SELECT_TEXT_CHANNEL and SELECT_VOICE_CHANNEL. Passing a null voice channel leaves the call. |
| `rpc.voice.read` | Approved partner access to GET_SELECTED_VOICE_CHANNEL, GET_VOICE_SETTINGS, VOICE_CHANNEL_SELECT, VOICE_SETTINGS_UPDATE, channel VOICE_STATE_CREATE/UPDATE/DELETE and SPEAKING_START/STOP. |
| `rpc.voice.write` | Approved partner access to SET_VOICE_SETTINGS. Discord can restrict concurrent voice controllers. |
| `rpc.notifications.read` | Approved partner access to NOTIFICATION_CREATE, which introduces new conversations. |
| `messages.read` | Read messages in existing channels via GET_CHANNEL and follow MESSAGE_CREATE. Without this grant Glaze skips history and message subscriptions. |

[Discord's scope table](https://docs.discord.com/developers/topics/oauth2#oauth2-scopes) describes `relationships.read` as a Social SDK scope with separate access terms. Glaze does not request it or import friends. GET_GUILDS lists servers and GET_CHANNELS lists channels in one server. Neither supplies a recent DM inbox. Glaze learns channel IDs from eligible notifications and reloads up to twelve recent channels and eight pins. Muted conversations without notifications may never appear. It does not download every server's history, post messages or mark anything read through a user API.

OAuth credentials stay in the Windows credential broker. The plugin saves account and channel IDs, pin order and expiry, with no message bodies in saved state. Avatar URLs are constructed from user IDs and hashes for [Discord's CDN](https://docs.discord.com/developers/reference#image-formatting). Local storage has 32 fixed portrait slots. Right-click a widget and choose **Disconnect Discord account** to sign out of all three faces. This clears the grant from Glaze, local pins, recent channels and cached avatars. The old widget's bot and secret fields are retired.

The scripted tests use an in-memory pipe peer and synthetic HTTP replies. They do not confirm an application's approval, real client consent, or Windows notification delivery on a particular machine.
