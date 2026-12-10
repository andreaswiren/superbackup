# Regenerates ../mockups/sections.html. Run:  python build.py
# Base CSS and the theme switcher are read from ../../mockups/index.html (read-only input).
import sys, re, importlib, os
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
import sb
SRC=os.path.join(HERE,'..','..','mockups','index.html')
OUT=os.path.join(HERE,'..','mockups','sections.html')
src=open(SRC,encoding='utf-8').read()
css=src[src.index('<style>')+7:src.index('</style>')].strip('\n')
after=src[src.index('</style>'):]
radios=''.join(re.findall(r'<input class="sw"[^>]*>',after))
switcher=re.search(r'<div class="switcher">.*?</div></div>',after,re.S).group(0)
extra=open(os.path.join(HERE,'extra.css'),encoding='utf-8').read()
frames=[]
for mod in ('f_a','f_b','f_c'):
    try: m=importlib.import_module(mod)
    except ModuleNotFoundError as e:
        if e.name!=mod: raise
        continue
    frames+=m.FRAMES
only=[int(a) for a in sys.argv[1:]]
html_frames='\n'.join(sb.fr(n,t,c,f()) for n,t,c,f in frames if not only or n in only)
intro=('<div class="pg-head"><h1>Superbackup — sections and menu structure</h1><p>%d static mockups at 1440 × 900 for the grouped sidebar, the new Containers and WSL sections, structured Settings, and the new-job and new-destination choosers. '
       'They use the tokens, spacing and components of the redesign in <span style="font-family:var(--mono)">design/redesign/mockups/index.html</span>; pick a theme below to redraw every frame in it. Icons are Lucide (ISC). No scripts, no external resources. The written specification is <span style="font-family:var(--mono)">design/redesign/sections/SECTIONS_SPEC.md</span>.</p></div>')%len(frames)
html=('<title>Superbackup — Sections</title>\n<style>\n%s\n%s</style>\n<div class="sbr">%s\n%s\n%s\n<div class="gallery">\n%s\n</div></div>\n')%(css,extra,radios,intro,switcher,html_frames)
open(OUT,'w',encoding='utf-8',newline='\n').write(html)
bad=[x for x in ('http://','https://','url(','@import','<script','<img','<link') if x in html.replace('https://pebble:14000/dir','')]
print(len(html),'bytes;',len(frames),'frames;',len(sb.used()),'icons; external refs:',bad)
print(' '.join(sb.used()))
