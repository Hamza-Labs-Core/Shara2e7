# Save and export

Shara2e7 saves PowerPoint files only, as `.pptx`. When a save would lose part of the file you opened, Shara2e7 names it first. See [What a saved file loses](#what-a-saved-file-loses).

## Save

Press <kbd>Ctrl+S</kbd>, or click **Save** in the title bar. Shara2e7 writes to the open file. It writes the new version beside the file, checks it, and only then puts it in place of the old one.

A new presentation has no file yet, and an OpenDocument file cannot be saved in its own format. For these, the **Save as .pptx** box opens.

A question opens first in these cases:

- **The file would lose something.** The question lists it, with the slides it is on.
- **Another program changed the file after you opened it.** Replacing the file discards those changes.

**Save a copy** keeps the file and asks for a new name. **Replace anyway** writes over the file. **Cancel** goes back.

If the file cannot be replaced, a message says why. It can be read-only, open in another program or have more than one name on the disk. Save a copy instead.

## Save as

1. Press <kbd>Ctrl+Shift+S</kbd> or <kbd>F12</kbd>, or click **File** and then **Save as .pptx**.
2. The **Save as .pptx** box shows a path. It is always `Presentation.pptx` in your Documents folder, also when you opened a file with another name.
3. Type the name and folder you want, then press <kbd>Enter</kbd> or click **Save**.

The name must end in `.pptx`. **Save as** never replaces a file. If the path is taken, the line says **Save failed. Choose an unused .pptx path and check write access.** Type a new name in the box.

After a save, the name in the title bar is the name of the new file, and <kbd>Ctrl+S</kbd> saves there.

## If a save was cut short

If the computer stops in the middle of a save, the file on the disk stays whole. The next time you open it, Shara2e7 tells you about the other version beside it, once. Click **Open it**, **Delete it** or **Keep it**.

## Export a copy

1. Click **Export** in the toolbar, or click **File** and then **Export a .pptx copy**.
2. The box shows `Export.pptx` in your Documents folder. Change it if you want.
3. Press <kbd>Enter</kbd> or click **Export**.

Export writes a copy of the presentation as it is now. The presentation keeps its unsaved changes, and its name does not change.

## Print or save as PDF

1. Press <kbd>Ctrl+P</kbd>, click **Print** in the toolbar, or click **File** and then **Print…** or **Save as PDF…**.
2. Look at the pages. They are the pages that will come out.
3. Under **Print**, choose what goes on the paper:
   - **Slides**: one slide on each page.
   - **Notes pages**: the slide with your notes below it. Long notes continue on the next page.
   - **Handouts**: 2, 3, 4, 6 or 9 slides on each page. With 3 slides there are lines to write on.
4. Choose the printer, copies, pages, paper, scale, sides and colour. When the presentation has hidden slides, choose whether they are printed too.
5. Click **Print**, or click **Save as PDF** and choose a name.

**Save as PDF…** makes pages as large as the slides. **Print…** starts with A4 paper. The PDF keeps the text, so you can search and copy it, in Arabic too. Web links work in it. Links from one slide to another do not.

You can print a presentation that is open for reading only.

## What a saved file loses

If you only change the background of slides, or hide and show slides, the file usually keeps everything else as it was. Any other change writes the slides again from what the editor holds.

When something would be lost, Shara2e7 lists it before it saves or exports. **Keep the original file** if the list names something you need.

These are saved: the slides and which of them are hidden, the notes as plain text, text boxes, shapes, pictures and tables, and for pictures the crop and the description, and for text the size, the colour, bold, italic, underline, direction, alignment and simple bullets.

These are lost from a file you opened:

- **Slides that opened as pictures.** They are saved as pictures. See [Slides that open as pictures](02-open-a-presentation.md#slides-that-open-as-pictures).
- **The design.** Layouts, masters, theme colours and theme fonts. Titles become ordinary text boxes. Slide numbers, dates and footers go.
- **Text formatting.** Fonts other than **Noto Naskh Arabic** and **Alexandria**, strikethrough, superscript, subscript, letter spacing, capitals, numbered lists, other bullets and levels, line and paragraph spacing, columns and the margins inside a box.
- **Tables.** Table styles and cell margins.
- **Transitions, animations and timings.** A plain fade between slides stays. Custom shows and the loop setting go.
- **Comments, sections, and names and descriptions of shapes.** The description of a picture stays.
- **Macros, add-ins and document properties.**

## What Shara2e7 refuses

- **The Shara2e7 program folder.** Updates replace that folder. Choose your Documents folder or another one.
- **A presentation that is still loading.** Wait a moment, then try again.
- **A presentation that is open for reading only.**

## Close with unsaved changes

A box asks **Discard unsaved changes?** It has **Discard changes** and **Cancel** only. To save, click **Cancel** first, then press <kbd>Ctrl+S</kbd>.
