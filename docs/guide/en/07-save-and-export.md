# Save and export

Shara2e7 saves PowerPoint files only, as `.pptx`. It writes a new file each time. For a PowerPoint file you opened, the new file keeps what was in it and changes only what you edited. A few things are still left out. See [What a saved file loses](#what-a-saved-file-loses).

## Save as

1. Press <kbd>Ctrl+S</kbd>, click **Save** in the title bar, or click **File** and then **Save as .pptx**.
2. The **Save as .pptx** box shows a path. It is always `Presentation.pptx` in your Documents folder, also when you opened a file with another name.
3. Type the name and folder you want, then press <kbd>Enter</kbd> or click **Save**.

The name must end in `.pptx`.

## A save never replaces a file

Shara2e7 writes a new file each time. It never replaces a file that already exists, not even the file you saved a moment ago. To save again, type a new name.

- If the path is taken, the line says **Save failed. Choose an unused .pptx path and check write access.** Type a new name in the box.
- The file you opened is never written over.
- After a save, the name in the title bar is the name of the new file.

## Export a copy

1. Click **Export** in the toolbar, or click **File** and then **Export a .pptx copy**.
2. The box shows `Export.pptx` in your Documents folder. Change it if you want.
3. Press <kbd>Enter</kbd> or click **Export**.

Export writes a copy of the presentation as it is now. The presentation keeps its unsaved changes, and its name does not change.

## What a saved file loses

If the new file will leave something out, a box lists it before you choose a name, with the slides it is on. Click **Save a copy** to go on, or **Cancel** to go back. If nothing is left out, there is no box.

From an ordinary PowerPoint file, these are left out:

- **Macros.**
- **The digital signature.** It is for the file as it was, so it cannot stay in a changed one.
- **Animations of some edited paragraphs.** An animation stays with its paragraph when you add, delete or move other lines. When you join or replace paragraphs and Shara2e7 cannot tell which text the animation was for, it takes the animation away.
- **A slide show setting such as "show slides 3 to 9".** It goes on to show the same slides when you add, delete or move slides. It is listed when one range can no longer say which slides to show.

These files lose more, and the box names each kind:

- **PowerPoint files that are put together in an unusual way**, such as those saved as "Strict Open XML Presentation". Their slides are written anew, so the design, fonts, animations, comments and more can go. Sometimes only some of the slides are affected.
- **OpenDocument files.** Each slide becomes a picture. See [Slides that open as pictures](02-open-a-presentation.md#slides-that-open-as-pictures).

Keep the original file when the box lists something you need.

## What Shara2e7 refuses

- **The Shara2e7 program folder.** Updates replace that folder. Choose your Documents folder or another one.
- **A presentation that is still loading.** Wait a moment, then try again.
- **A presentation that is open for reading only.**

## Close with unsaved changes

A box asks **Discard unsaved changes?** It has **Discard changes** and **Cancel** only. To save, click **Cancel** first, then press <kbd>Ctrl+S</kbd>.
