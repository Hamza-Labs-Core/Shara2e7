# Save and export

Shara2e7 saves PowerPoint files only, as `.pptx`. It writes a new file each time and leaves the opened file as it is. See [What a saved file loses](#what-a-saved-file-loses).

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

A PowerPoint file keeps what it has. Parts you did not edit are written back as they were: layouts, themes, fonts, charts, SmartArt, video, animations, transitions, comments, sections and the rest. An object you edit keeps the rest of its look, its links and its animation.

These are lost:

- **Macros.** The new file is a `.pptx`, which cannot hold them.
- **A digital signature.** It is only good for the file as it was.
- **Animations of some edited paragraphs.** An animation stays with its paragraph when you add, delete or move other lines. When you join or replace paragraphs and Shara2e7 cannot tell which text the animation was for, it takes the animation away.
- **The animation of a group you take apart, and of steps that start with a click on an object you delete.** The objects stay, without that animation.
- **A slide number or date whose text you change.** It becomes ordinary text. Its size, font and colour can change without that.
- **Comments, and some links, of slides you paste into another presentation.** Slides pasted together keep their links to each other. A link to a slide that was not pasted is taken away. A slide you cut and paste in the same presentation keeps everything, unless you paste it with the design of another slide.
- **Some "show slides 3 to 9" settings.** The show goes on to have the same slides when you add, delete or move slides. This is lost only when one range can no longer say which slides those are.
- **Slides that opened as pictures.** They are saved as pictures. See [Slides that open as pictures](02-open-a-presentation.md#slides-that-open-as-pictures).

A PowerPoint file that is built in an unusual way, such as one saved as "Strict Open XML Presentation", and every OpenDocument file, loses more: its design, animations and comments, for example.

When something is lost, Shara2e7 says so before you save, with the slides it is on. Click **Save a copy** to go on, or **Cancel** to go back. Keep the original file if you need any of it.

## What Shara2e7 refuses

- **The Shara2e7 program folder.** Updates replace that folder. Choose your Documents folder or another one.
- **A presentation that is still loading.** Wait a moment, then try again.
- **A presentation that is open for reading only.**

## Close with unsaved changes

A box asks **Discard unsaved changes?** It has **Discard changes** and **Cancel** only. To save, click **Cancel** first, then press <kbd>Ctrl+S</kbd>.
