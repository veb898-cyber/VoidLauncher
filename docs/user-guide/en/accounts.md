# Accounts

**English** | [Русский](../ru/accounts.md)

[← User Guide](../README.md) · [Documentation index](../../README.md)

VoidLauncher can keep several Minecraft accounts and use one of them to launch the game. The Accounts page supports Microsoft accounts, Ely.by accounts and local offline accounts. This guide explains how each type signs in, how to switch the active account, how sign-out works, and how account data is stored.

> **Before you start:** install VoidLauncher as described in [Installation and first launch](installation.md). An account is required to launch Minecraft, but you can create instances before adding one.

## Account types

| Type | How it signs in | Internet required | Skin and cape | Multiplayer |
|---|---|---|---|---|
| **Microsoft** | Microsoft device-code sign-in; the account must own Minecraft: Java Edition | Yes | Skin and cape can be managed from the launcher | Works on normal online-mode servers, subject to their rules |
| **Ely.by** | Ely.by username or email and password | Yes | Skin is changed on the official Ely.by website | The server must support Ely.by authentication |
| **Offline** | A local username; no external authentication | No sign-in request | No skin or cape editor in the launcher | Online-mode servers reject it; offline-mode servers may allow it |

Only Microsoft accounts prove ownership of Minecraft: Java Edition. Ely.by and offline accounts are separate identities and do not authenticate with Mojang.

## The Accounts page

Open **Accounts** in the sidebar. The page header contains three buttons:

- **Add Offline**
- **Add Ely.by**
- **Add Microsoft**

The account list appears below. Each card shows the account name and type. The selected account is highlighted and shown in the large skin preview.

The badges have these meanings:

| Badge | Meaning |
|---|---|
| **ACTIVE** | This account is used to launch the game. |
| **LICENSED** | This is a Microsoft account. |
| **SIGN-IN REQUIRED** | The Microsoft account is saved, but no saved sign-in is available. Sign in again before launching. |

If no accounts exist, the page shows **No accounts added yet. Add an offline, Ely.by, or Microsoft account to get started.**

## Add a Microsoft account

Use the Microsoft account that owns Minecraft: Java Edition.

1. Open **Accounts**.
2. Select **Add Microsoft**.
3. In the **Sign In** dialog, select **Sign in with Microsoft**.
4. A short device code appears. Select the code to copy it if needed, then select **Open Microsoft Login**.
5. Enter the code on the Microsoft page and complete the sign-in in your browser.
6. Return to VoidLauncher. The dialog shows **Waiting for authorization...** until the account is added.

A successfully added Microsoft account becomes the active account. You can add more than one Microsoft account; each one keeps its own saved session. Signing in again with the same Microsoft account updates that account rather than creating a duplicate.

### Microsoft sign-in flow

Microsoft sign-in uses a device code:

- VoidLauncher asks Microsoft for a temporary code.
- You enter the code on the Microsoft page in your browser.
- The launcher checks periodically until Microsoft confirms the sign-in.
- Your Microsoft password is entered on the Microsoft page, not in VoidLauncher.

The code is temporary. Do not share it with anyone. If it expires, is denied or the browser is closed, the dialog returns to its initial state and may show an error; start the sign-in again to get a new code.

The account must have a Minecraft: Java Edition profile. If Microsoft reports that the account does not own the game or has no Minecraft profile, use an account that owns Java Edition.

### If Microsoft sign-in fails

| Problem | What to do |
|---|---|
| The code expired or was denied | Close the dialog and start **Add Microsoft** again. |
| The launcher cannot reach Microsoft | Check the internet connection, proxy settings and the Windows date and time. Try again. |
| Microsoft says the account does not own Minecraft | Use the Microsoft account that owns Minecraft: Java Edition. |
| The account shows **SIGN-IN REQUIRED** | Select **Add Microsoft** and sign in with the same Microsoft account to restore its saved session. |
| The saved session expired during launch | Sign in again through **Add Microsoft**. The account entry remains, but launching requires a valid session. |

The launcher refreshes a saved Microsoft session when possible. If the session can no longer be refreshed, launching reports an error. Sign in again through **Add Microsoft**; the account entry remains in the list.

## Add an Ely.by account

1. Open **Accounts**.
2. Select **Add Ely.by**.
3. Enter your **Ely.by Username or Email**.
4. Enter your **Password**.
5. Select **Add**.
6. Check whether the new account is marked **ACTIVE**. If it is not, select it and choose **Make active**.

Ely.by is a separate account service, not a Mojang account. The launcher sends the password to Ely.by for authentication and stores the resulting access token; the password itself is not saved as an account field. If the username, email or password is rejected, verify the credentials and try again.

Ely.by skins are changed on the official Ely.by website. Use the **Ely.by skin change** button on the account card to open the help dialog and the **Open ely.by/skins** link.

For in-game Ely.by skins, the launcher can load the pinned authlib-injector agent. This is controlled by **Settings → General → Ely.by Skin Integration**; the component is downloaded and verified before launch. In-game skins also require the server to support Ely.by authentication or a server-side skin plugin. A Mojang online-mode server will not accept an Ely.by account, and the client agent alone cannot make an arbitrary server accept it.

## Add an offline account

1. Open **Accounts**.
2. Select **Add Offline**.
3. Enter a **Username**.
4. Select **Add**.
5. Check whether the new account is marked **ACTIVE**. If it is not, select it and choose **Make active**.

An offline username must be 3–16 characters long and contain only Latin letters, digits and underscores. Cyrillic characters are not allowed.

Offline accounts are local:

- There is no password and no Mojang authentication.
- The account does not prove ownership of Minecraft.
- The launcher does not provide a skin or cape editor for offline accounts.
- Online-mode servers reject offline accounts. Offline-mode servers may accept them, subject to their own rules.

## Choose and switch the active account

The account marked **ACTIVE** is the one VoidLauncher uses to launch the game.

- To switch, select another account and choose **Make active**.
- Switching does not sign out or remove the other accounts. Their saved sessions remain.
- A newly added Microsoft account becomes active automatically.
- An offline or Ely.by account may be added without becoming active; check the badge and use **Make active** if needed.
- If no account is marked active, choose **Make active** before launching. The launcher does not select an account automatically.

If you remove the active account, no other account becomes active automatically. Choose **Make active** for the account you want to use.

## Sign out and remove a saved account

The Accounts page uses **Sign out** for both ending the saved sign-in and removing the account entry:

1. Select the trash button on the account card.
2. Read the confirmation **Sign out of this account?**
3. Confirm with **Sign out**.

The confirmation states that the account will be removed from the launcher along with its saved sign-in. You can add it again at any time.

This action:

- removes the local account entry;
- removes its saved tokens from the Windows credential vault;
- does not delete your Microsoft or Ely.by account on the external service;
- leaves no active account if you removed the active one; choose **Make active** for the next account you want to use.

There is no separate **Log out but keep the account** action on the Accounts page. If you want to keep the account in the list, do not confirm **Sign out**. If sign-out fails, the account remains and an error is shown; try again.

## Skins and capes

### Microsoft skins and capes

For a Microsoft account with a saved session:

1. Select the account.
2. Select **Change Skin** (the shirt button on the account card).
3. Choose a PNG skin file.
4. In the **Skin variant** dialog, choose **Classic** or **Slim**.
5. Select **Confirm**.

The skin is sent to Microsoft and applies to the Minecraft profile. The **Cape** section lists the available capes; select a cape to apply it, or choose **No cape** to remove it.

If the account shows **SIGN-IN REQUIRED**, restore the Microsoft session before changing the skin or cape. Use **Refresh skin** if an avatar or skin preview is stale.

### Ely.by skins

Ely.by skin changes are made on the official Ely.by website:

1. Select the Ely.by account.
2. Select the **Ely.by skin change** button.
3. Read the help dialog and select **Open ely.by/skins**.
4. Sign in on the website and choose a skin.

The launcher cannot upload an Ely.by skin directly.

### Offline accounts

Offline accounts do not have a launcher skin editor or cape controls. They use a local identity that is not linked to Mojang or Ely.by.

## Security and data storage

VoidLauncher stores saved sign-in data in the **Windows Credential Manager**, which is protected by Windows DPAPI and tied to the current Windows user. Tokens are not written into the account list file or displayed in the interface.

- **Microsoft:** the launcher never asks for your Microsoft password. Sign-in happens on the Microsoft page; the launcher stores the resulting session tokens in the credential vault.
- **Ely.by:** the password is used for the Ely.by sign-in request and is not stored as an account field. The access token is stored in the credential vault.
- **Offline:** there is no password or external token. The local account name and profile metadata are stored with the account list.
- **Sign out:** removes the saved account entry and its credential-vault entries for that account.

Saved accounts are tied to your Windows user. Anyone who can use your Windows session may be able to launch with the saved accounts, so lock your computer when you leave it. Do not share device codes, passwords or tokens, and do not paste them into bug reports or public issues.

## Multiplayer restrictions

| Account type | Server compatibility |
|---|---|
| **Microsoft** | Normal online-mode servers accept a Microsoft account that owns Minecraft: Java Edition, subject to whitelists, bans and server rules. |
| **Ely.by** | The server must support Ely.by authentication. A Mojang online-mode server rejects Ely.by accounts; the skin agent does not change that. |
| **Offline** | Online-mode servers reject offline accounts. Offline-mode servers may allow them, but the username is not verified. |

An account does not grant access to a server by itself. Server whitelists, bans, permissions and authentication settings still apply.

## Common problems

| Problem | What to do |
|---|---|
| Microsoft code is rejected or expired | Start **Add Microsoft** again and use a new code. |
| Microsoft sign-in cannot connect | Check the internet connection, proxy settings and Windows date and time. |
| Microsoft account does not own Minecraft | Use the Microsoft account that owns Minecraft: Java Edition. |
| Account shows **SIGN-IN REQUIRED** | Add the same Microsoft account again to restore its saved session. |
| Ely.by sign-in fails | Verify the username/email and password, check the connection and try again. The password is not saved, so it must be entered again. |
| Offline username is rejected | Use 3–16 characters: Latin letters, digits and underscores only. Cyrillic is not allowed. |
| Cannot join a server | Check whether the server is online-mode, offline-mode or Ely.by-compatible and use an account that matches its authentication. |
| Skin does not update | Use **Refresh skin**; for Microsoft, restore the session first. For Ely.by, change the skin on the Ely.by website. |
| Sign-out fails | The account remains in the list. Read the error and try again. |
| Accounts do not load | Select **Retry** on the Accounts page and check the connection. |

## Related guides

- [Installation and first launch](installation.md)
- [Instances and Mod Loaders](instances-and-loaders.md)
- [VoidLauncher overview](overview.md)
- [User Guide](../README.md)
- [Documentation index](../../README.md)
