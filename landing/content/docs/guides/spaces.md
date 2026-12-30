---
title: "Spaces & Files"
description: "Organize project files, keep per-file bot chats, and review documents."
---

A **Space** is a workspace folder for collaborating with your bot team on real files.

## My Space

Desktop keeps the linked folder and existing files when you turn off the Space plugin. Turn on Space to browse the full folder tree or manage general files and pages. With the browser off, you can still open direct links and use enabled editors for specific projects. If Desktop needs to reconnect, check **Plugins**.

**My Space** is your single workspace folder owned by the RushDino desktop app. Add files locally on your desktop or ask bots to create and update documents directly while keeping paths scoped inside the Space.

Ask a bot to browse a folder or find files by name. It can show one folder at a time and narrow a search by file type. If you know the path, give it directly.

To save a new document, name the destination, for example `Marketing/Ideas.md`. The bot can create missing folders and returns a link once Desktop confirms the save. A new document cannot replace an existing file. Ask for an edit to change one.

## Open a file

In a direct chat, every My Space file that Desktop can display opens in a separate window with the original **Thread** on the right. Click the preview for a document, spreadsheet, web page, code file, picture, PDF, canvas, slide deck, song or video project.

PDFs show the top of the first page. On macOS, Word files and PowerPoint decks show a page or cover slide when available. Excel and CSV previews show the first few rows as a table.

Use **Play** on an audio or video preview to listen or watch in chat. Video controls sit inside the frame. Hover or start playback to show the seek bar. Pause or drag along the track to seek. Click the file name or **Open file** beside the player to open the full viewer. In a canvas or slide deck, switch between **Properties** and **Thread** using the header buttons. Your messages appear on the right and the bot replies on the left. Hover over a message in **Thread** to see **Copy** beside your message or below a bot’s reply. Ask for changes in the box below the conversation, use **+** to attach a file or the microphone to dictate. Use the chat button to hide the thread. If you switch chats in the main window, choose **Return to Original Chat** to resume. Files opened from group replies use the file’s team chat.

Markdown opens in a centered reading view. Choose **Edit** to change the document, then **Reading View** to read it again. When the editor cannot preserve the formatting, use **Edit Source** instead. For documents, tables and web pages, choose **History** beside **Thread** to review saved versions. Select **Thread** to return to the conversation.

In My Space, click a file to open it in the same window. The file takes the whole window: the sidebar steps aside while you work on it and comes back when you leave. The back arrow and `⌘W` take you back to where you were, and the path in the page header opens the folders above the file.

- **Documents, tables, canvases, slides, songs, and video projects** open in their own editor. Longer documents list their headings beside the text.
- **Web pages** (`.html`) open running. See [Pages](#pages).
- **Pictures, audio, video, and PDFs** open in a viewer: zoom and pan pictures, scrub audio and video, and page through PDFs.
- **Word, Excel and PowerPoint files** open for reading in the macOS app, as do `.rtf` and `.odt`. Page through the slides, switch between a workbook's sheets, and zoom, from the tools at the bottom. A file saved again in its own app shows its new content where you were. To change it, ask a bot, or choose **Open in default app** from the menu in the page header. A line under the header says what can't be shown, such as a workbook's charts. On Windows and Linux a click shows the file in its folder.

If you leave a page with edits that aren't saved yet, RushDino asks what to do with them first.

## Export a file

Click the download button in the page header to save what you made as a file that others can open without RushDino. The menu lists the types that fit the file you are in.

| In My Space | Exports as |
| --- | --- |
| Document (`.md`) | Word (`.docx`), PDF |
| Table (`.csv`, `.tsv`) | Excel (`.xlsx`) with working formulas, or a plain table with their results |
| Slides | PowerPoint (`.pptx`) with your speaker notes, PDF, or the slide you are on as a PNG |
| Canvas | PDF with a page for each frame, the picked frame as a PNG, a picked drawing as an SVG |
| Web page (`.html`) | One `.html` file with everything it loads, PDF |
| Song, video project | WAV, MP4 and SRT, from their own **Export** buttons |

- **You get what is on the screen**, with edits you haven't saved, or the earlier version you are looking at.
- **Document PDFs** use A4 pages with searchable text. You can select and copy text across page breaks.
- **PowerPoint slides stay editable.** Titles, texts and lists can be rewritten. Everything behind them, such as charts, shapes and backgrounds, is one picture. Animations and buttons don't come along, and neither do the slides you skip when presenting.
- **A page in one file** opens in any browser, offline too. It holds the data the page has kept so far, so look at what is in it before you send it. What it uses from your connectors or asks your bot works only in RushDino.
- **A line under the header** names any picture or file that could not be read and is missing from the export.

<Note>
PDF, PowerPoint and PNG exports need the macOS app. Word, Excel, `.html` and SVG exports work everywhere.
</Note>

## Pages

Ask your bots for a dashboard, a report, a small tool or a prototype, and they write it as a page: one `.html` file, with pictures, styles or data in files beside it when it needs them.

- **It runs as soon as you open it**, inside the RushDino window. When a bot saves a change, the page loads again and stays where you had scrolled to.
- **Its source is one click away.** Click the code button in the page header to read or edit it, and again to go back to the running page.
- **Every save is kept.** The history button lists the versions with who saved each one. Pick one to look at it, then click **Restore this version** to bring it back. The versions after it stay in the list.
- **Bots see what you see.** They look at the page as it runs, at the size of a computer or a phone, and read its errors before they tell you it is done. If something in a page fails, a line above it says what, and you can ask the team to fix it from there.

A page runs offline: it can load files in My Space and nothing else, from the web or from your computer. A link to a file opens it in RushDino, ready to read or edit, and links to websites open in your browser.

### Pages with data

A page can be a small app of your own: a task list, an expense log, a dashboard over your spreadsheets. Say what you want to keep, read or do, and your bots build it in.

- **It keeps what you enter.** A page saves to a file beside it: `plan.html` keeps its data in `plan.data.json`. You and your bots can read and change that file, and the open page shows the change at once. The file goes along when you rename or delete the page. A page keeps up to 1 MB.
- **It reads your files.** A page can show the CSV, JSON and Markdown files anywhere in My Space, and loads again when one of them changes.
- **It uses your connectors.** A page can read from the services you connected under **Settings › Connectors**, such as your latest mail. It names the tools it uses in its source, and can use no others. Your accounts and keys never reach the page.
- **It changes things only when you click.** Before a page sends a mail or changes a record, RushDino checks that this is what the button you clicked says. When that isn't clear, nothing happens and the page says why.
- **It asks your bot.** A page can ask a question, such as a summary of the numbers on screen, and show the answer. Dino's model answers without tools and without your chats, and it counts in your usage.

While a bot looks at a page, or while you look at an earlier version, the page saves nothing, sends nothing and asks nothing. Opened in another browser it still runs, with the data of that browser and without connectors or questions.

<Note>
Pages run in the macOS app. On Windows and Linux a page opens as its source, with its history.
</Note>

## Canvases

A canvas is a board of frames: screens, drawings, or variations of one idea side by side. Each frame is a web page or an SVG drawing, and it runs on the board, so buttons, scripts and animations work as they will in the end.

- **Look around** with two fingers on the trackpad, and pinch to zoom. `⌘1` shows every frame, `⌘0` goes to full size.
- **Move and size frames** by dragging them or their edges. They snap to each other. Hold `⌥` while you drag for a copy, and sweep over several frames to align them, space them evenly or move them together.
- **Change what is in a frame** without its source. Click a frame, then an element in it: drag it, stretch it, or set its colors, spacing, layout and text beside the board. Double-click a text to write in it. Every change goes into the frame's own file.
- **Try a frame** with the play button in the dock. The pointer then works in the frames, and `esc` brings you back to editing.
- **Point and ask.** Pick an element, open the team chat and say what you want. The bots get the file and the lines it is in, and their cursors show where they work.
- **Go back.** `⌘Z` undoes changes across frames, moved, copied and deleted ones too. The history button lists what the picked frame held after each save, with who saved it.
- **Export** all frames as a PDF, or the picked one as a picture. See [Export a file](#export-a-file).

### One design for every frame

Frames can share their colors, text styles and repeated parts, such as a menu bar. Change one of them once and every frame shows it, without loading again.

- **See what is shared.** Click an empty spot of the board and open the properties. **Shared styles** lists the colors, text styles, fonts and sizes the frames have in common. When they share nothing yet, **Ask the team to set it up** asks your bots to do it.
- **Use a shared color.** The color of an element shows its name, such as *accent*, when it is a shared one. Choose another from the list, or the icon beside a color to swap it for a shared one.
- **Change one or all.** Pick a button and set **Change** to **Every .button**. What you change next goes to every button that looks like it. **This one** keeps the change to the button you picked.
- **Change a text style** with **Style**: the text then looks like the others with that style.
- **Edit a repeated part** in any frame, by clicking in it or writing in it. The change shows wherever the part is used.

What frames share is in ordinary files too: a `.css` file for colors, sizes and styles, and a `.js` file for repeated parts. They can be anywhere in My Space, so pages can use the same ones. A frame you add takes over what the frames beside it share.

A canvas is a folder that ends in `.canvas`. Its frames are ordinary `.html` and `.svg` files, folders in it are the pages of the board, and `canvas.json` keeps where the frames lie.

<Note>
Frames run in the macOS app. On Windows and Linux they show as pictures, and simple shapes of SVG frames can be edited.
</Note>

## Slides

Ask your bots for a presentation, or choose **New › Slides** in My Space. The slides are listed on the left, the one you work on is in the middle, and your speaker notes are under it. Each slide is a web page or an SVG drawing, so it can hold live charts, animations and buttons.

- **Change a slide** the way you change a frame of a canvas: click an element to drag it or set its colors and text beside the slide, double-click a text to write in it, and share colors and text styles between slides.
- **Arrange the deck.** Drag a slide in the list to another place. Right-click it to add, duplicate or delete a slide, or choose **Skip when presenting** to keep it out of the talk. `⌘Z` undoes all of this.
- **Write notes** for what you want to say. Only you see them, never your audience.
- **Present** from the slide you are on. The slides fill the screen, and when a second display is connected they go there, while your notes stay on this one. Turn slides with the arrow keys, space, a clicker or a click, and end with `esc`. A slide you click in the list is shown next.
- **Export** the deck to PowerPoint or PDF. See [Export a file](#export-a-file).

What your audience sees is the deck as it was when you clicked **Present**. Changes you make meanwhile show the next time you present.

A deck is a folder that ends in `.slides`. Its slides are ordinary `.html` and `.svg` files of 1920 by 1080, and `slides.json` keeps their order, your notes and which ones are skipped.

<Note>
Slides run, present and export in the macOS app. On Windows and Linux they show as pictures, and you can still arrange them and write notes.
</Note>

## Tables

A `.csv` or `.tsv` file opens as a table you can edit, and **New › Table** starts an empty one. Ask your bots to fill it, or type in it yourself.

- **Write** by picking a cell and typing. `tab` goes to the next cell, and `return` to the row below. To change what is in a cell, double-click it or press `return`.
- **Calculate** with formulas as in Excel or Google Sheets. Type `=` and click the cells you want, such as `=SUM(E2:E9)`. A result is written like the numbers it comes from, so amounts stay amounts. Pick several numbers to see their sum and average without a formula.
- **Fill several cells** from one formula. `=SORT(FILTER(A2:E9,B2:B9="Drinks"),5,-1)` lists the drinks with the best-selling first, and `=UNIQUE(B2:B9)` names each kind once. The results go into the empty cells to the right and below, and follow the cells they come from. If something is in the way, the formula shows `#SPILL!` until you clear it.
- **Copy and paste** within a table, or to and from Excel, Numbers and Google Sheets.
- **Sort and filter** from the menu on a right-click. **Show only** keeps the rows with the same value, and a line above the table brings the others back.
- **Search** with `⌘F`, and undo with `⌘Z`.
- **Export** to Excel with your formulas in it, also those with functions that RushDino can't work out itself. See [Export a file](#export-a-file).

The first row stays in view when it holds the names of the columns. If RushDino gets that wrong, right-click the first row and change **First row is names**.

The file stays a plain CSV that other apps open. RushDino saves your formulas in it and rewrites only the rows you change. A page, a chart or a bot that reads the file gets the results. A CSV has no room for colors, column widths or a second sheet, so a table has none of these to save.

You can edit files of up to 8 MB, about 100,000 rows. Larger ones show their start.

## Per-file team chat

Every file in a Space has its own group chat. Click the chat button in the page header to show it beside the file. Say what you want done, and the bots whose role it touches take a part each, work on the file and report back in one message. [Groups](groups.md) describes how they split the work.

- What you select in a song, a video, a canvas or a slide goes with your message, so the bots know what *"make this louder"* is about. The chat box shows it as **Selected**. Click its **×** to leave it out.
- Each bot at work has a named cursor on the page. It rests on the place the bot took on, such as *Drums* or a heading, and moves to what the bot just changed.
- All your bots are in the chat. Click the faces at the top of it to take a bot out of this file, or to bring it back.
- Bots that work on the same file save in turn, and each reads the newest version before it saves.
- Bots can run code to check their work, such as adding a table up again. The code runs on the server, in a folder that is cleared later. It can't change your files.

## Preview a video edit

Click the timeline or drag the playhead to find a cut. While you drag, the preview uses smaller images and may skip frames on long timelines. Release the mouse to see the exact frame at full preview resolution. On a Mac, RushDino starts preparing that frame as you drag so it appears sooner. Use **←** and **→** to check a cut one frame at a time.

Press **Space** or click **Play** to start the picture and sound there. Press **Space** again to pause on the current frame.

The preview stops on the last frame. Click **Play** or press **Space** to replay it from the beginning.

On supported Macs, RushDino prepares picture and sound from the original local MP4, MOV or M4V files as soon as you open an edit. Press **Play** without building a preview first. Cuts, speed, framing, color, sound levels, fades and still image overlays play directly.

The playhead can keep moving with the video while the timeline redraws. RushDino keeps the opening frames of recent clips in memory and briefly holds the first clip's starting audio so you can reopen an edit faster. Changes to the source, picture or sound refresh the affected parts.

Edits with captions, titles, moving overlays, face retouching, audio denoising or unsupported media use a rendered preview. On projects longer than a minute, playback can start from a short section while RushDino prepares the next one and builds the full preview in the background. You can pause or move to another cut while it builds. If the player runs low on buffered frames, RushDino gives playback priority over building the full preview.

If your computer gets busy, playback can skip late frames to keep up with the sound. This doesn't remove any frames from your export.

Choose **Build Preview** to prepare the full timeline without starting playback. You can still press **Play** while it builds. Changes to pictures or sound can require a new preview.

Pick a frame and open the team chat to check which clip and time will go with your message. The team also gets the timeline frame, the clip’s frame range, the source time and playback speed. If a teammate moves or retimes the clip, the playhead follows the selected moment when RushDino can identify it. A change to the project name or source transcript alone keeps the ready preview.

## Retouch faces in a video

In a video project, click a clip on the timeline and scroll its settings to **Retouch**. **Natural** is a light touch-up in one click, and the sliders under it change one thing each:

- **Skin**: smooth skin, even tone, blemishes, brighten, dark circles and smile lines.
- **Features**: bright eyes, bigger eyes, slim nose, white teeth, mouth size and smile.
- **Face**: slim face, narrow jaw and chin length.

Slim face, chin length, mouth size and smile also go below 0, for the opposite effect.

While you drag a slider, the frame on screen shows the result. When you let go, RushDino renders the preview again. **Apply to all clips** copies the clip's retouch to every other clip, and **Reset** plays it as filmed. Exports have the same retouch as the preview.

Every face in a clip gets the same settings. If RushDino finds no face in a clip, it says so and leaves the clip unchanged. Faces are found on your Mac and the video is never uploaded for it. Retouch needs the macOS app: other systems open the project but can't render a retouched clip.

## Ask a bot about a PDF or an Office file

Drop a contract, a report or a price list into My Space and ask about it: "What does `contract.pdf` say about late payment?", "Compare the totals in `budget.xlsx` with last year's". Bots read these files while the RushDino app is open on the linked computer:

- **PDFs** page by page, with columns and tables in the order you read them. A bot can also look at a page, so scans, charts and signed forms work with a model that can see pictures.
- **Word** documents with their headings, lists, tables, footnotes and comments. Tracked changes read as if you had accepted them.
- **Excel** workbooks sheet by sheet, hidden ones too, with the results and the formulas behind them.
- **PowerPoint** decks slide by slide, with the speaker notes and the numbers behind charts.

Long files are read in parts, and you can point to a page: "Start at page 40 of `manual.pdf`". Files with a password can't be read. Older files (`.doc`, `.xls`, `.ppt`) and `.rtf` and `.odt` are read in the macOS app.

The text and pages a bot reads go to the provider of the model it runs on, like everything else in a chat.

## Have a bot work on your files

Ask in any chat while the RushDino app is open on the linked computer. It can stay behind your other windows, and on a Mac its window can be closed as long as its icon is in the menu bar:

- **Change an Office file**: "Put the new price in `offer.docx`", "Add June to `budget.xlsx`", "Fix the typos in `pitch.pptx`". Fonts, colors and layout stay as they are, and formulas are worked out again with the new numbers.
- **Make one**: "Write the contract as a Word file", "Give me the price list as Excel". Any document, table, page, canvas or deck in My Space can also become one of the types under [Export a file](#export-a-file), beside the original.
- **Tidy up**: "Move last year's reports into `2025`", "Name the photos after the day they were taken". Bots rename, move, copy and delete files and folders. They never write over another file by moving or copying one.

**You can go back.** RushDino keeps what an Office file held before each change, for as long as the versions fit in 256 MB, and always the last one. Open the file, click the history button and pick a version to look at it or restore it. A file that is deleted, by you or by a bot, goes to the hidden folder `.rushdino-local-trash` in My Space.

What bots can't do yet:

- Change a PDF, or a file with a password or a signature. Older files (`.doc`, `.xls`, `.ppt`) can be read, not changed.
- Add slides to a PowerPoint file or take them out, or change its pictures and charts. Ask for a deck in My Space when you want new slides.
- Update links in other files to a file that moved.

## Ask a bot to watch a video

Bots can work with the videos in My Space while the RushDino app is open on the linked computer:

- **Watch**: "What happens in `talk.mp4`?" The bot looks at up to 12 frames at a time, from the whole video or around the moment you name. In a video project it sees what the export would show.
  The bot can check individual frames without exporting a movie. If the project or a source changes during the check, RushDino asks the bot to read the frames again.
- **Listen** to the original sound with “Where do I stumble or start over in `talk.mp4`?” An audio-capable model can hear up to three minutes per call. If the bot only received text or measurements, it should say so.
- **Save the sound**: "Take the audio out of `talk.mp4`." The bot saves `talk.m4a` beside the video, and never replaces a file with that name.
- **Retouch**: "Soften the skin a little in `cut.rdvideo`." The bot looks at the faces, sets the retouch sliders on one clip or on all of them, and looks again. The sliders show what it set, so you can fine-tune it or click **Reset**.

### Remove retakes from a recording

Try “Edit `talk.mov` to remove false starts. Keep the complete explanations, examples and ending. Export the result and fix any repeated or clipped words you hear.”

The bot can listen to the edited `.rdvideo` project before exporting the first MP4. It compares the draft with the original, checking for repeated starts, clipped words, missing list items, quantities and incomplete examples. It can correct several passages together and listen to those changes before exporting. The project preview plays the selected clips in timeline order. Keep the source files in My Space.

Sound previews support up to 50 clips per window at normal speed, with sound enabled and denoising off. They require FFmpeg and ffprobe with the `fd:` protocol on the linked desktop. For other edits, the bot can check the original recordings and listen to the exported MP4.

- `listen_audio` sends the requested sound to the selected model for the next reply. This works with GPT-6.3 Astra through an OpenAI sign-in and supported audio models on OpenRouter or Vercel. Availability depends on your account and model.
- `transcribe_words` runs an optional local recognizer on the RushDino server. It estimates the start, end and confidence of each word in up to 45 seconds of speech. Intervals of 20 seconds or less use finer pause detection. A recognizer can skip a false start or get a name wrong.
- `inspect_audio` measures quiet intervals, waveform peaks and levels on a compressed mono preview. Similar sounds and peaks near clipping are clues to investigate.
- `review_joins` combines the audio around up to six edits with pictures immediately before and after each edit. With explicit source ends, `cut` returns the duration, `join_times` and groups of edits in `review_windows`. The bot can use these to check the saved MP4 and make another revision if needed.

To enable local word timings, install `faster-whisper` in a Python environment on the server and provide a local CTranslate2 Whisper model directory containing `model.bin`, `config.json` and `tokenizer.json`. Set `RUSHDINO_WHISPER_PYTHON` to the absolute path of that environment’s Python executable and `RUSHDINO_WHISPER_MODEL` to the absolute model directory in the server environment, then restart the server. The worker uses the CPU and loads local weights only. Direct listening works independently of this setup. Install FFmpeg on the server for audio decoding.

### Cut a video and check the export

Try “Keep seconds 1–3 and 8–12 of `Demo.mp4`, play the second part at double speed, then export and check the result.”

The bot can assemble up to 50 ranges from MP4, MOV, M4V or WebM files in any order. It creates a new editable `.rdvideo` project, leaves the sources untouched and refuses to overwrite an existing project. Keep the source files in place. Choose landscape, portrait or square, or let the first clip determine the shape. Speeds range from 0.1× to 8×. This example gives a four-second timeline with a join at two seconds.

For a short vertical edit, ask for a draft for TikTok, Reels or Shorts. Your bot can propose an opening from the recording and check the angle with you. It can place editable titles and phrase captions on the finished timeline, with room for phone controls in portrait, and zoom individual clips up to 1.35× around the center. Time text against the edited speech, including any speed changes.

Once the desktop starts exporting, the bot can wait up to a minute per status check. This saves model turns for reviewing and correcting long videos.

For a final check, the bot can decode the **saved MP4**, compare its dimensions, timing and sound track to the request, and inspect frames on both sides of a join. It checks up to three minutes per call and can continue through longer files. It flags black sections, frozen pictures and silence for review. A dark transition, a still slide or a pause in speech can be intentional. Ask for timestamps to see what the bot checked. A transcript alone cannot establish lip sync.

The full video stays on the linked computer. For sound actions, the computer sends the selected MP3 excerpt to the RushDino server. Direct listening and join review send audio to the selected model when supported. Visual checks send pictures. Local word recognition and level checks send the resulting text or measurements to the model. Plain `transcribe` can send audio through your connected OpenAI or Gemini transcription service. Saving the sound runs on the linked computer.

Update the server first, then the linked desktop app. Install [FFmpeg and ffprobe](https://ffmpeg.org) on that computer. The bot needs tool search and a model that can see images for visual checks. Command-line agents cannot use the My Space video tool. RushDino bundles the `video-understanding` and `video-editing` skills for these tasks.

For a **chat attachment** or a **server workspace file**, a bot with visual tools can compare up to 12 frames at selected times in one image. For editable cuts and the local export check, use files in My Space.

## Document reviews

- Teammates can request **document reviews** directly on drafts so you can inspect feedback and approve or request changes side by side with the content.

<Tip>
Audio and song projects inside a Space open in the built-in [Music Studio](music.md).
</Tip>


## Shared Markdown drafts

Ask for a reusable draft in a direct desktop chat, or specify “chat only” to keep the answer in the conversation. A saved file stays in My Space. Its link opens the current file. If the linked computer is offline, a pending save still needs confirmation. When a direct chat has ended and the desktop confirms the save, RushDino can return the file link to that chat without another model request. It checks the file version and access again, and skips links already delivered. A cancelled or expired save may need a new request.

Bots can work on separate sections of the same Markdown file. A task needs explicit edit access to the file or section. A review assignment stays read-only. Save any open edits first. If the same section changed, have the bot read the latest text and reconcile the changes. Use version history to inspect or restore an earlier draft.
