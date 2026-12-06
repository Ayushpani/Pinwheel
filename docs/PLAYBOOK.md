# Pinwheel Playbook

How Pinwheel becomes the file tool everyone reaches for: the missions that make it unlike anything else, how it gets to Linux, how it stays fast and accessible, how the open-source project is run, and how it spreads.

Everything here follows the rules in [VISION.md](VISION.md) and [NO-AI.md](../NO-AI.md): offline, no AI, one gesture, nothing nagging.

---

## 1. The one-line story

> **Drag. Shift. Drop.** Change any file the moment you drag it. Free, offline, open source.

The sharper hook for social posts:

> **Stop uploading your passport photo to random websites.** Pinwheel does it on your own computer, in one drag.

Every converter people use today is a website: upload, wait, download, and hope they deleted your file. Pinwheel's story is **faster, private and free**, all at once. Lead with that.

---

## 2. Missions: what makes Pinwheel unlike anything else

Ordered by how much each one makes Pinwheel feel like nothing else, weighed against what it costs to build.

| # | Mission | What people see | Why nobody has it |
|---|---|---|---|
| 1 | **The wheel knows where you're dropping** | Drag over WhatsApp and the first choice is "WhatsApp photo"; over Gmail it's "fits in email"; over an exam portal, that portal's exact photo rule | Converters don't know the destination. Pinwheel sees which app or browser tab is under the pointer when you press Shift |
| 2 | **Drop-through** | Pick JPG, keep holding: the converted file rides on with the pointer and drops straight into the browser or chat | Every tool makes you convert, then go and find the file |
| 3 | **Form kit** | "Exam photo + signature, 20–50 KB, 200 × 230 px": crop, white background, exact size, in one drop | People spend hours on this, mostly on ad-filled websites |
| 4 | **One size budget for a batch** | "These 40 photos, under 25 MB in total": Pinwheel splits the budget across them | Tools only target each file on its own |
| 5 | **Paste the rules** | Copy a form's requirements text; Pinwheel turns it into a spec card with a plain parser, no AI | Spec cards otherwise wait on someone to write them |
| 6 | **Safe to share** | One slice strips location, the hidden uncropped preview inside cropped photos, Word authors, comments and tracked changes | People don't know these leaks exist |
| 7 | **Size X-ray** | "3 photos are 92% of this 40 MB PDF": shrink just those | Tools treat files as black boxes |
| 8 | **Undo anything** | Every result can be undone from the message or the history, for 30 days | Converters are one-way |
| 9 | **Paste as…** | Hotkey while pasting: "Paste as JPG under 1 MB", "PNG" or "plain text" | Conversion at the moment of pasting, with no file in between |
| 10 | **Recipes you can share** | A recipe is a tiny text file: "Blog image = 1600 px, WebP, under 300 KB, remove location". One click to install from the gallery | Presets are usually locked inside an app |

**Build order:** 2 and 8 first, because they make every drop feel magic and safe. Then 1, Pinwheel's signature. Then 3, because it reaches millions of students and job seekers. The rest come after.

---

## 3. Linux: how Pinwheel gets there

The engine and every conversion already run on Linux; the command-line tool works today. What is left is the desktop app. Linux desktops differ, so it ships in layers, each useful on its own.

| Layer | Works on | How |
|---|---|---|
| **L1. Right-click menu** | Every desktop, including GNOME on Wayland | A "Pinwheel" entry in Files (Nautilus), Dolphin, Nemo and Thunar opens the wheel for the selected files. No drag needed, and fully keyboard-friendly |
| **L2. Drag + Shift, as on Windows** | X11 sessions (Linux Mint, Xfce, older Ubuntu) | XInput2 watches for Shift during a drag; the wheel is a see-through always-on-top window that accepts the drop (XDND) |
| **L3. Drop zone** | KDE Plasma and wlroots desktops on Wayland | Wayland does not let apps watch keys during another app's drag, so a slim strip at the screen edge (layer-shell) turns into the wheel when a drag reaches it |
| **L4. GNOME extension** | GNOME on Wayland (Ubuntu, Fedora) | A small GNOME Shell extension shows the wheel during drags, talking to the same engine |

**Shared code:** the wheel's drawing, rings, settings and job handling are already free of Windows code (`render.rs`, `geometry.rs`, `slices.rs`, `job.rs`, `prefs.rs`). The first Linux step is to move them into a shared `pinwheel-ui` crate that both apps use. The Linux app itself uses GTK 4, showing the same drawn wheel.

**Packaging:** Flathub (with no network permission, which proves the privacy promise), AppImage, `.deb`, and the AUR. All free.

---

## 4. Speed and motion

Speed is a feature. Each budget below is a test that must pass.

| Moment | Target | State |
|---|---|---|
| Shift → wheel visible | 1 frame | Window made at start-up and kept hidden ✔ |
| Wheel appears | 120 ms grow-and-fade from the pointer; fade only when Windows animations are off | Done ✔ |
| Hover → hint in the middle | Instant | Done ✔ |
| Hover → size estimate | 200 ms | Next: encode a small sample |
| After the drop | The wheel shrinks into a progress ring at the pointer, then a result chip you can drag | Next |
| 12 MP photo HEIC → JPG | 500 ms | Next: libvips and Windows' own HEIF codec |
| Idle | 0% CPU, under 50 MB memory | Event-driven ✔; measure in CI |

**Motion rules:**
- One purposeful animation per moment, never decoration.
- Ease out, under 200 ms.
- Always respect reduced motion.

---

## 5. Accessible to everyone

- **Keyboard:** the wheel opens with a hotkey on selected files (no drag needed); arrow keys choose a slice, Enter runs it, Esc closes it.
- **Screen readers:**
  - every slice gets a spoken name and result through UI Automation on Windows and AT-SPI on Linux ("Convert to JPG, about 340 kilobytes")
  - the guide is plain HTML, so it is readable today
- **Seeing:**
  - high contrast and system text size are followed
  - colour never carries meaning alone: a greyed slice also says why in words
- **Motor:**
  - big targets, 44 × 44 points or more
  - mouse button 4 as the trigger, for one-handed use
- **Language:**
  - plain words everywhere, as in the guide
  - translations through Weblate, right-to-left included
- **Testing:** every release is checked with Narrator, NVDA and Orca, keyboard only, and 200% text size.

---

## 6. Running it as an open-source project

People star, share and contribute to projects that look cared for. Set these up before the launch:

1. **README that sells in 5 seconds:**
   - the logo
   - "Drag. Shift. Drop."
   - a 10-second GIF
   - three bullet promises
   - one download button per system
2. **Releases:**
   - signed Windows builds (SignPath, free)
   - Linux builds
   - a short, friendly changelog each time
3. **CONTRIBUTING.md:**
   - how to build in 3 commands
   - the no-AI rule
   - "good first issue" labels on 10 small, real tasks, such as a new spec card, a translation or a file type
4. **Community spaces:**
   - GitHub Discussions for ideas and show-and-tell
   - issue templates for bugs (asks for the log file) and spec cards
5. **Project files:**
   - CODE_OF_CONDUCT.md (Contributor Covenant)
   - SECURITY.md, since custom actions run commands
   - a public roadmap (ROADMAP.md, FEATURES.md)
6. **Community repositories:**
   - spec cards and recipes, each card with its official source and a "last verified" date
   - easy first contributions that bring people back
7. **Translations:** on Hosted Weblate, free for open source. Every translation is a new country's launch.
8. **Funding:** GitHub Sponsors, which pays for the Apple signing fee later.

---

## 7. Going viral: the launch plan

### What makes people share it
- **A wow in under 10 seconds.** Record exactly this:
  1. drag an iPhone HEIC photo
  2. press Shift
  3. drop on JPG
  4. it lands in WhatsApp Web

  No narration needed. This GIF is the most important marketing asset.
- **A number to repeat.** "5.6 MB → 426 KB, 92% smaller, in 0.3 seconds."
- **An enemy everyone shares.** Ad-filled converter websites that take your files.
- **Something to feel smart about.** "Did you know you can do this with one drag?"

### Content that works
| Format | Example | Where |
|---|---|---|
| 10-second screen recording, no sound needed | HEIC → JPG → straight into a chat | X, Reddit, LinkedIn, README |
| "Life hack" vertical video, 20–30 s | "Exam photo under 50 KB in 2 seconds, without any website" (also in Hindi and other languages) | YouTube Shorts, Instagram Reels |
| Before/after | A folder of 200 photos → one ZIP under 25 MB | X, Reddit |
| Privacy explainer | "What happens to the passport you upload to a converter site?" | Blog post, LinkedIn |
| Developer story | "How we draw a wheel within one frame of a key press, in Rust" | Hacker News, dev.to, r/rust |

### Where to launch, in this order
1. **Soft launch (week 1).** Friends, a few student and office groups, and r/SideProject. Collect real feedback and testimonials, and fix rough edges.
2. **Listings.**
   - Package managers: winget, then Flathub.
   - Lists of good software: awesome-windows, awesome-open-source, awesome-linux and AlternativeTo (list it as an alternative to online converters and to File Converter).
3. **Launch day (a Tuesday).** Post each one with the GIF and a short, honest story:
   - **Hacker News:** "Show HN: Pinwheel, convert any file by pressing Shift while you drag it (open source, offline)". Post at about 8–10 am US Pacific, and answer every comment for the whole day.
   - **Product Hunt:** the same day.
   - **Reddit:** r/windows, r/software, r/opensource and r/rust.
4. **Week 2: press.** Short, personal emails with the GIF to:
   - How-To Geek, XDA, Neowin and Ghacks
   - for Linux, OMG! Ubuntu, It's FOSS and Linuxiac
5. **Week 3: the student wave.** Exam-form videos and posts in student communities (r/Indian_Academia, Telegram exam groups, YouTube education creators), timed with big application windows such as SSC, UPSC, NEET and JEE.
6. **Linux launch.** A second launch moment when the Linux app ships: r/linux, r/kde, r/gnome, Hacker News again.

### Rules that keep growth honest
- No pop-ups asking for stars, no "Made with Pinwheel" stamps on files, no telemetry.
- Growth comes from the product being shareable, not nagging.
- Measure with public numbers only: GitHub stars, release downloads, winget and Flathub install counts.
- Answer every issue within a day for the first month. Early users become the community.

### 30 / 60 / 90 days
- **30 days:**
  - signed Windows release on winget
  - README with the GIF
  - "Drop-through" and "Undo"
  - 10 good-first-issues
  - launch on Hacker News, Product Hunt and Reddit
- **60 days:**
  - the destination-aware wheel
  - the form kit with the most-used exam cards
  - the Linux right-click menu (L1)
  - translations in 5 languages
- **90 days:**
  - Linux drag + Shift (L2) and the KDE drop zone (L3)
  - Flathub
  - recipe gallery
  - second launch moment
