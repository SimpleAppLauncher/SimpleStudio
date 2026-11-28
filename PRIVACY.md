# Privacy Notice for SimpleStudio (draft)

Version: 0.1.0 · Effective date: November 28, 2026

This notice is for SimpleStudio. "We" means the people who make the app. "You" means the person using it. We wrote this in plain words. If a word is not clear, open an issue at https://github.com/SimpleAppLauncher/SimpleStudio/issues.

## What the app does

SimpleStudio runs on your computer. It is a chat app for an AI model that lives on your computer. You point the app at a model file. You type a message. The model answers. This all happens on your machine.

You do not need an account. You do not sign in. You do not give us your name or email just to use the app.

## What the app does NOT do

- It does not collect your chats.
- It does not send your chats to a cloud.
- It does not send your chats to us.
- It does not watch what you type to follow you around.
- It does not use tracking tools to count what you do for ads or stats.
- It does not show ads.
- It does not sell your data.
- It does not use your words to train another AI model.
- It does not ask for an API key. There is no key to buy or paste in today.

If we ever add a feature that sends data out, it will be off until you turn it on. We will tell you clearly first.

## What stays on your computer

**Your chats.** The words you type and the answers you get are saved on this device, in this app's local storage. That is a small space your webview keeps just for this app. The app does not send that space to anyone. Images are not saved with your chats today. The image button is hidden. The app works with text only for now.

**Your settings.** The app saves your choices, such as ports and model paths, in one small file on your Mac:

`~/Library/Application Support/SimpleStudio/settings.json`

Old settings from the earlier app name (LiteStudio) are read once and moved over.

**Your logs.** The app keeps short notes about what it did, so problems can be fixed. These notes stay on your computer in a small log file under the app's data folder, and the app also keeps a short recent copy in memory. Logs are never uploaded. The app keeps at most a few old log files and deletes the oldest one.

**Your model files.** The models are files on your computer. By default the app looks in a folder such as `~/.lmstudio/models`. It reads those files. It does not upload them.

## What never leaves your computer

Your chat words, your settings, your logs, and your model files are not sent out by this app. There is no account, no cloud upload, no tracking, no ads, and no selling of data.

## The small server inside the app

The app runs a small server so its window can talk to its own engine. Today that server listens only on `127.0.0.1`. That is a special address that means "this computer only." Other computers cannot reach it.

Later we may add a way for other devices on your network to use the app. That would be a choice you turn on yourself. It would be off by default. If you turn it on, other devices on your network may be able to send requests to your app and see the answers. Only turn it on if you trust those devices. We will tell you before you turn it on.

## Model files and their makers

The app does not make the AI models. Other people do. Each model maker has its own rules and license. Those rules are not our rules. Check the model's own page to see what you may do with it. The app only loads the file you point it at.

## Deleting your data and getting a copy

There is no delete button or export button yet. We plan to add both.

You can remove the settings file shown above. You can clear this app's local storage in your webview or browser settings. That removes saved chats from this device.

## The AI can be wrong

The model can make things up. It can be wrong about facts. Check important answers with a trusted source or a grown-up.

This app is not for medical, legal, money, or emergency help. Do not use it to make a diagnosis, sign a contract, move money, or call for help.

## Copyright and contact

The app and its parts belong to their owners. The name SimpleStudio and its look may be protected. This notice does not grant any license and makes no legal promise.

Questions? Open an issue at https://github.com/SimpleAppLauncher/SimpleStudio/issues.

## Version and changes

Version: 0.1.0. Effective date: November 28, 2026.

We may change this notice. When we do, we will update the version and date at the top.

---

## Can a kid answer this? (comprehension check)

1. Do you need an account to use the app? — No.
2. Does the app send your chats to a cloud? — No.
3. Does the app show ads? — No.
4. Does the app sell your words? — No.
5. Do you need an API key today? — No.
6. Where are your chats saved? — On this device, in the app's local storage.
7. Can other computers reach the app's server today? — No. It listens on this computer only.
8. Are image attachments working today? — No. The button is hidden; the app is text-only.
9. Can the AI be wrong? — Yes.
10. Is this app for emergency help? — No.
