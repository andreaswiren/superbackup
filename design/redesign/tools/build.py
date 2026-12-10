import sys, io
from derive import THEMES
import css_gen, f1, f2, f3, icons
OUT=sys.argv[1]
def fr(n,title,cap,html):
    return '<section class="fr" id="f%s"><h2><small>%02d</small>%s</h2><p class="cap">%s</p>%s</section>'%(n,n,title,cap,html)
F=[]
F.append(fr(1,'Main window — Dashboard',
 'The new shell: a darker outer frame (<b>bg_rail</b>) that carries the top bar, sidebar and status bar with no dividing lines, and one floating content panel (<b>bg_canvas</b>, radius 10, 1px hairline). Every surface in Graphite is a pure neutral — R, G and B are equal — and the only colour on screen is the copper accent plus status marks. The per-screen search moved into the top bar; the vault state sits beside the window buttons; Settings and About are pinned to the bottom of the sidebar. A running job keeps its progress bar, throughput line and per-destination rows.',
 f1.dashboard()))
F.append(fr(2,'Jobs — list and details pane',
 'Selecting a row opens a details pane on the right instead of leaving the list, the way a file manager shows properties beside the file. Enter or “Open job” still goes to the full job page. Table headers lose their filled band and rows drop from 42 to 36px. The third row shows the hover state.',
 f1.jobs()))
F.append(fr(3,'Restore — dual pane, mid-drag',
 'Left is the backup (destination and snapshot pickers, read-only tag); right is this PC. The pane that has keyboard focus carries a solid accent outline; the pane under a drag turns into a <b>dashed accent outline with a 10% accent wash</b> and states in words what a drop will do. The header button does exactly the same thing without dragging (<b>F5</b>). Dragging right-to-left is not offered: a snapshot cannot be written to, so nothing in the right pane can be picked up toward the left and the left pane never shows a drop outline.',
 f1.restore_drag()))
F.append(fr(4,'Restore — confirmation after the drop',
 'Nothing is written until this sheet is confirmed. It says what, from which snapshot, to where, how much, and whether there is room; it reports collisions found by a pre-flight check before asking for the one decision that matters. <b>Skip</b> is the default because it cannot destroy anything. Focus lands on the primary button.',
 f1.restore_confirm()))
F.append(fr(5,'Terminal panel under Git — split, one pane elevated, “+” menu open',
 'The dock is a second floating panel under the content, separated by a 6px draggable gap. One tab holds two panes side by side. The <b>elevated pane is red for its whole life</b>: shield, the word “Administrator”, a tinted header with a 2px stripe and a 1px red frame — while the copper outline still shows which pane has focus. Elevated shells are a separate, labelled section of the “+” menu so one can never be opened by accident. Git rows gain an “open terminal here” button.',
 f2.terminal_frame()))
F.append(fr(6,'Terminal + cheatsheet (git tab), search typed',
 'The cheatsheet is a window-level panel on the right, not part of the dock: a reference list needs height, and it stays useful with the terminal collapsed. Typing filters across all groups and marks the match. Each entry copies on click; the second button <b>inserts the command at the prompt of the focused pane without pressing Enter</b> — the dashed underline in the terminal is the inserted text, still editable. This frame also shows the stacked split.',
 f2.cheat_frame()))
F.append(fr(7,'Cheatsheet — gh or gt not installed',
 'The two tools install differently and the cards say so. <b>gh</b> comes from winget, run visibly in a terminal tab. <b>gt</b> is not in winget, so superbackup downloads the official build from gitea.com and checks it against the release’s published checksums before placing it; a mismatch installs nothing. Commands stay readable while the tool is missing, but dimmed, and “insert” is disabled. The gt tab carries a one-line note that it replaces tea.',
 f2.cheat_states()))
F.append(fr(8,'Settings → Appearance',
 'Mode chooses Light, Dark or System; the dark and light themes are chosen separately so System can switch between two themes you picked. Every card is a live miniature drawn with that theme’s real tokens. The accent swatches override the theme’s accent everywhere; the first swatch returns to the theme’s own. Custom themes sit beside the built-ins and behave the same.',
 f3.appearance()))
F.append(fr(9,'Custom theme editor',
 'A custom theme is a copy of a built-in with a new name. You edit <b>twelve seed colours</b>; the other tokens are derived, so a theme cannot end up half-styled. The preview is the real shell drawn with the theme being edited, and the readability card shows measured contrast — colours that would be too faint are nudged at build time rather than refused. Export and import are a single JSON file.',
 f3.editor()))
F.append(fr(10,'The ten built-in themes',
 'The same window fragment in every theme, drawn from the seed values in <b>themes.json</b> through the derivation rules in SPEC.md §4. Seven dark, three light; Carbon is true black, Contrast meets 7:1 for text, Slate is the one blue-leaning theme and reproduces the previous look.',
 f3.strip()))
F.append(fr(11,'Locked',
 'Locked is still a state of the whole window: no sidebar, no search, no terminal or cheatsheet toggles. The unlock card and the five most recent runs float on the bare shell.',
 f3.locked()))
F.append(fr(12,'New Google Drive destination — Sign in with Google',
 'Two ways to connect stay side by side: signing in (recommended) and the existing Google Drive for Desktop folder. After sign-in the card shows the account, the folder superbackup created, and one plain sentence about the limit of its access (<b>drive.file</b>: only files it created). “Use my own Google client ID” is a collapsed disclosure underneath. The production button must follow Google’s sign-in branding rules; the mockup uses a neutral button on purpose.',
 f3.google()+f3.google_states()))

radios=''.join('<input class="sw" type="radio" name="sbr-theme" id="sw-%s"%s>'%(t['id'],' checked' if t['id']=='graphite' else '') for t in THEMES['themes'])
labels=''.join('<label for="sw-%s" class="t-%s" title="%s"><i></i>%s</label>'%(t['id'],t['id'],t['description'],t['name']) for t in THEMES['themes'])
sel_css=''.join('#sw-%s:checked~.switcher label[for=sw-%s]{border-color:#E08A5C;color:#fff;background:#1E1E1E}'%(t['id'],t['id']) for t in THEMES['themes'])
css=open('base.css',encoding='utf-8').read()
html=('<title>Superbackup Redesign</title>\n<style>\n%s\n/* ---- themes: derived from themes.json seeds by the rules in SPEC.md section 4 ---- */\n%s\n%s\n</style>\n'
      '<div class="sbr">%s\n<div class="pg-head"><h1>Superbackup redesign</h1><p>Twelve static mockups at 1440 × 900. Pick a theme below to redraw every frame in it; frame 10 always shows all ten. Icons are Lucide (ISC). No scripts, no external resources.</p></div>\n'
      '<div class="switcher"><div><span class="l">Theme</span>%s</div></div>\n<div class="gallery">\n%s\n</div></div>\n')%(css,css_gen.all_theme_css(),sel_css,radios,labels,'\n'.join(F))
open(OUT,'w',encoding='utf-8',newline='\n').write(html)
print(len(html),'bytes;',len(icons.used()),'icons:',' '.join(icons.used()))
