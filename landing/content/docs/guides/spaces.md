---
title: "Space & Files"
description: "Organize local files in Space and edit documents, tables, canvases, slides, songs, and videos."
---

**Space** is your local workspace folder (`~/.rushdino/space`) owned by the RushDino desktop app.

## Space

Desktop keeps your local folder (`~/.rushdino/space`) and existing files when you turn off the Space plugin. Turn on Space to browse the full folder tree or manage general files and pages. With the browser off, you can still open direct links and use enabled editors for specific projects.

## Open a file

In a direct chat, every Space file that Desktop can display opens in a separate window with the original **Thread** on the right. Click the preview for a document, spreadsheet, web page, code file, picture, PDF, canvas, slide deck, song or video project.

PDFs show the top of the first page. On macOS, Word files and PowerPoint decks show a page or cover slide when available. Excel and CSV previews show the first few rows as a table.

Use **Play** on an audio or video preview to listen or watch in chat. Video controls sit inside the frame. Hover or start playback to show the seek bar. Pause or drag along the track to seek. Click the file name or **Open file** beside the player to open the full viewer. In a canvas or slide deck, switch between **Properties** and **Thread** using the header buttons. Your messages appear on the right and the bot replies on the left. Hover over a message in **Thread** to see **Copy** beside your message or below a bot’s reply. Use the chat button to hide the thread. If you switch chats in the main window, choose **Return to Original Chat** to resume.

Markdown opens in a centered reading view. Choose **Edit** to change the document, then **Reading View** to read it again. When the editor cannot preserve the formatting, use **Edit Source** instead. For documents, tables and web pages, choose **History** beside **Thread** to review saved versions. Select **Thread** to return to the conversation.

In Space, click a file to open it in the same window. The file takes the whole window: the sidebar steps aside while you work on it and comes back when you leave. The back arrow and `⌘W` take you back to where you were, and the path in the page header opens the folders above the file.

- **Documents, tables, canvases, slides, songs, and video projects** open in their own editor. Longer documents list their headings beside the text.
- **Web pages** (`.html`) open running. See [Pages](#pages).
- **Pictures, audio, video, and PDFs** open in a viewer: zoom and pan pictures, scrub audio and video, and page through PDFs.
- **Word, Excel and PowerPoint files** open for reading in the macOS app, as do `.rtf` and `.odt`. Page through the slides, switch between a workbook's sheets, and zoom, from the tools at the bottom. A file saved again in its own app shows its new content where you were. To change it, ask a bot, or choose **Open in default app** from the menu in the page header. A line under the header says what can't be shown, such as a workbook's charts. On Windows and Linux a click shows the file in its folder.

If you leave a page with edits that aren't saved yet, RushDino asks what to do with them first.

## Export a file

Click the download button in the page header to save what you made as a file that others can open without RushDino. The menu lists the types that fit the file you are in.

| In Space | Exports as |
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

A page runs offline: it can load files in Space and nothing else, from the web or from your computer. A link to a file opens it in RushDino, ready to read or edit, and links to websites open in your browser.

### Pages with data

A page can be a small app of your own: a task list, an expense log, a dashboard over your spreadsheets.

- **It keeps what you enter.** A page saves to a file beside it: `plan.html` keeps its data in `plan.data.json`. The open page shows external changes at once, and the data file moves or deletes alongside the page. A page keeps up to 1 MB.
- **It reads your files.** A page can show the CSV, JSON and Markdown files anywhere in Space, and loads again when one of them changes.

While you look at an earlier version, the page saves nothing. Opened in another browser it still runs, with the data of that browser.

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

What frames share is in ordinary files too: a `.css` file for colors, sizes and styles, and a `.js` file for repeated parts. They can be anywhere in Space, so pages can use the same ones. A frame you add takes over what the frames beside it share.

A canvas is a folder that ends in `.canvas`. Its frames are ordinary `.html` and `.svg` files, folders in it are the pages of the board, and `canvas.json` keeps where the frames lie.

<Note>
Frames run in the macOS app. On Windows and Linux they show as pictures, and simple shapes of SVG frames can be edited.
</Note>

## Slides

Choose **New › Slides** in Space to create a presentation. The slides are listed on the left, the one you work on is in the middle, and your speaker notes are under it. Each slide is a web page or an SVG drawing, so it can hold live charts, animations and buttons.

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

<Tip>
Audio and song projects inside Space open in the built-in [Music Studio](music.md).
</Tip>
