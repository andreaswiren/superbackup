# Shared helpers for the sections mockup (shell, icons, small widgets).
import re, os
# Lucide icon bodies (ISC licence, https://lucide.dev), dumped once into icons.json so this
# generator needs nothing outside this folder. To add an icon, add its name and SVG body there.
import json
HERE=os.path.dirname(os.path.abspath(__file__))
_lucide=json.load(open(os.path.join(HERE,'icons.json'),encoding='utf-8'))
_cache={}
def _load(name):
    assert name in _lucide, 'icon not in icons.json: '+name
    return _lucide[name]
def ic(name,size=16,cls='',style=''):
    if name not in _cache: _cache[name]=_load(name)
    c=(' class="%s"'%cls) if cls else ''
    s=(' style="%s"'%style) if style else ''
    return ('<svg%s%s width="%d" height="%d" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" '
            'stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">%s</svg>')%(c,s,size,size,_cache[name])
def used(): return sorted(_cache)
MARK_D="M 15.36 99.84 A 84.48 84.48 0 0 1 99.84 15.36 L 395.52 15.36 A 42.24 42.24 0 0 1 437.76 57.6 L 437.76 80.832 A 19.008 19.008 0 0 1 418.752 99.84 L 245.568 99.84 A 19.008 19.008 0 0 0 226.56 118.848 L 226.56 334.272 A 19.008 19.008 0 0 1 207.552 353.28 L 34.368 353.28 A 19.008 19.008 0 0 1 15.36 334.272 Z"
def mark(size=16):
    return ('<svg width="%d" height="%d" viewBox="0 0 512 512" fill="currentColor" aria-hidden="true"><path d="%s"/>'
            '<path d="%s" transform="translate(58.88 58.88) rotate(180 226.56 226.56)"/></svg>')%(size,size,MARK_D,MARK_D)

# ---------- small widgets ----------
def btn(label, icon=None, cls='', kbd=None, style=''):
    return '<span class="btn %s"%s>%s%s%s</span>'%(cls,(' style="%s"'%style) if style else '', ic(icon,16 if 'sm' not in cls else 14) if icon else '', label, (' <kbd style="border:0;padding:0;color:inherit;opacity:.75">%s</kbd>'%kbd) if kbd else '')
def ib(icon, cls='', size=16, title=''):
    return '<span class="ib %s"%s>%s</span>'%(cls,(' title="%s"'%title) if title else '',ic(icon,size))
def ra(icon, title='', cls=''):
    return '<span class="ra %s" title="%s">%s</span>'%(cls,title,ic(icon,14))
def bdg(kind,label,icon=None):
    icons={'ok':'circle-check','warn':'triangle-alert','bad':'octagon-x','info':'refresh-cw','neu':None}
    i=icon if icon is not None else icons[kind]
    return '<span class="bdg %s">%s%s</span>'%(kind, ic(i,14) if i else '', label)
def pill(n): return '<span class="pill">%s</span>'%n
def chip(label, icon=None): return '<span class="chip">%s%s</span>'%(ic(icon,13) if icon else '',label)
def tag(label): return '<span class="tag">%s</span>'%label
def chk(on=False, cls=''):
    return '<i class="chk %s %s">%s</i>'%('on' if on else '',cls, ic('check',12) if on==True else (ic('minus',12) if on=='mix' else ''))
def rad(on=False): return '<i class="rad%s"></i>'%(' on' if on else '')
def tog(on=True): return '<i class="tog%s"></i>'%(' on' if on else '')
def combo(label, style='', icon=None): return '<span class="combo"%s>%s%s %s</span>'%((' style="%s"'%style) if style else '', ic(icon,14) if icon else '', label, ic('chevron-down',14))
def flt(label, n=None, sel=False, dot=None):
    d=('<i class="dotc" style="background:var(--%s)"></i>'%dot) if dot else ''
    c=('<span class="n">%s</span>'%n) if n is not None else ''
    return '<span class="flt%s">%s%s%s</span>'%(' sel' if sel else '',d,label,c)
def st(kind,label):
    col={'run':'ok','stop':'t3','exit':'t3','bad':'bad','warn':'warn','info':'info','pause':'warn'}[kind]
    hollow=kind in('stop','exit')
    return '<span class="stt"><i class="dotc%s" style="%s:var(--%s)"></i>%s</span>'%(' hol' if hollow else '', 'border-color' if hollow else 'background',col,label)
def banner(kind, html, icon=None):
    icons={'warn':'triangle-alert','info':'info','ok':'circle-check','bad':'octagon-x'}
    return '<div class="banner %s">%s<span>%s</span></div>'%(kind, ic(icon or icons[kind],16,style='margin-top:2px'), html)
def kv(pairs, cols='92px 1fr', style=''):
    return '<div class="kv" style="grid-template-columns:%s;%s">%s</div>'%(cols,style,''.join('<span class="t3">%s</span><span>%s</span>'%(k,v) for k,v in pairs))
def table(cols, head, rows, style=''):
    """cols: css grid template; head: list; rows: list of (cells, cls) or raw html strings."""
    h='<div class="tbl" style="%s"><div class="tr th" style="grid-template-columns:%s">%s</div>'%(style,cols,''.join(head))
    for r in rows:
        if isinstance(r,str): h+=r; continue
        cells,cls=r
        h+='<div class="tr %s" style="grid-template-columns:%s">%s</div>'%(cls,cols,''.join(cells))
    return h+'</div>'
def th(label, sort=False, right=False):
    if sort: return '<span class="row" style="gap:4px;color:var(--t1)%s">%s %s</span>'%(';justify-content:flex-end' if right else '',label,ic('arrow-down',12))
    return '<span%s>%s</span>'%(' style="text-align:right"' if right else '',label)

# ---------- shell ----------
def navitem(k,label,icon,sel,cnt=None,dot=False,collapsed=False):
    extra=''
    if not collapsed:
        if cnt is not None: extra='<span class="cnt">%s</span>'%cnt
        if dot: extra='<i class="dot"></i>'
    lab='' if collapsed else '<span>%s</span>'%label
    return '<div class="nav%s"%s>%s%s%s</div>'%(' sel' if k==sel else '',(' title="%s"'%label) if collapsed else '',ic(icon),lab,extra)
def navg(label, right='', collapsed=False, closed=False):
    if collapsed: return '<div class="navsep"></div>'
    return '<div class="navg"><span>%s</span><span class="sp"></span>%s%s</div>'%(label,right,ic('chevron-right' if closed else 'chevron-down',12))

def engine_card(state='running', wsl=True, ctx='desktop-linux'):
    if state=='running':
        d='<div class="row" style="gap:8px"><i class="dotc" style="background:var(--ok)"></i><b>Docker</b><span class="t3 mono" style="font-size:11.5px">%s</span><span class="sp"></span>%s</div><div class="l2">5 of 6 containers running</div>'%(ctx,ic('chevrons-up-down',13,style='color:var(--t3)'))
    elif state=='stopped':
        d=('<div class="row" style="gap:8px"><i class="dotc" style="background:var(--bad)"></i><b>Docker</b><span class="t3 mono" style="font-size:11.5px">%s</span><span class="sp"></span>%s</div><div class="l2">Engine is not running</div>'
           '<div style="margin:6px 0 2px">%s</div>')%(ctx,ic('chevrons-up-down',13,style='color:var(--t3)'),btn('Start Docker Desktop','play','sm',style='width:100%;justify-content:center'))
    else: d=''
    w=''
    if wsl:
        w=('<div class="hr" style="margin:7px -10px"></div>' if d else '')+'<div class="row" style="gap:8px"><i class="dotc" style="background:var(--ok)"></i><b>WSL</b><span class="t3" style="font-size:11.5px">2</span><span class="sp"></span><span class="t2" style="font-size:12px">1 of 2 running</span></div>'
    return '<div class="eng">%s%s</div>'%(d,w)

def sidebar(sel, collapsed=False, docker='running', wsl=True, containers=True, closed=()):
    c=collapsed
    h='<div class="side%s">'%(' icons' if c else '')
    if not c: h+='<div class="host"><b>AWPC34</b><span>a3f9c2d1</span></div>'
    else: h+='<div class="hostm" title="AWPC34 · a3f9c2d1">AW</div>'
    it=lambda *a,**k: navitem(*a,sel=sel,collapsed=c,**k)
    h+=it('dashboard','Dashboard','layout-dashboard')
    h+=navg('Backup',collapsed=c)
    h+=it('jobs','Jobs','repeat',cnt=4)+it('destinations','Destinations','hard-drive',cnt=2)+it('restore','Restore','history')+it('activity','Activity','list',dot=True)
    if containers:
        ctx='' if docker!='running' else '<span class="ctx" title="Docker context">desktop-linux</span>'
        if docker=='stopped': ctx='<span class="ctx off" title="Engine is not running">off</span>'
        h+=navg('Containers',ctx,collapsed=c)
        n=(lambda v: v) if docker=='running' else (lambda v: None)
        h+=it('containers','Containers','container',cnt=n(6))+it('compose','Compose','layers',cnt=n(1))+it('images','Images','disc-3',cnt=n(10))
        h+=it('volumes','Volumes','database',cnt=n(10))+it('networks','Networks','network',cnt=n(4))+it('csnap','Snapshots','gallery-vertical-end',cnt=14)
    if wsl:
        h+=navg('WSL',collapsed=c)
        h+=it('wsl','Distributions','square-terminal',cnt=2)+it('wsnap','Snapshots','gallery-vertical-end',cnt=5)
    h+=navg('Developer',collapsed=c,closed='dev' in closed)
    if 'dev' not in closed or c:
        h+=it('git','Git','git-branch',cnt=3)+it('credentials','Credentials','key-square')
    h+='<div class="grow"></div>'
    if c:
        col={'running':'ok','stopped':'bad','none':'t3'}[docker]
        h+='<div class="nav" title="Docker: desktop-linux — 5 of 6 running · WSL: 1 of 2 running">%s<i class="edot" style="background:var(--%s)"></i></div>'%(ic('activity'),col)
    else:
        if containers or wsl: h+=engine_card(docker if containers else 'none', wsl)
    h+=it('settings','Settings','settings')
    return h+'</div>'

def topbar(search='Search', locked=False, term=False, narrow=False):
    l='<div class="l"><span class="brand">%s%s</span>%s<span class="vsep" style="margin:0 2px"></span>%s<span class="ib" style="color:var(--t-dis)">%s</span></div>'%(mark(15),'' if narrow else ' superbackup',ib('panel-left',title='Hide sidebar  Ctrl+B'),ib('arrow-left',title='Back  Alt+Left'),ic('arrow-right'))
    mid='<div class="srch"%s>%s<span>%s</span><kbd>Ctrl+K</kbd></div>'%(' style="width:300px"' if narrow else '',ic('search',14),search)
    if locked: v='<span class="vault lk">%s Locked</span>'%ic('lock',14)
    else: v='<span class="vault">%s %s</span>'%(ic('lock-open',14),'Unlocked' if narrow else 'Unlocked · locks in 30 min')
    r='<div class="r">%s%s<span class="wc">%s</span><span class="wc">%s</span><span class="wc">%s</span></div>'%(ib('square-terminal','on' if term else '',title='Terminal  Ctrl+`'),v,ic('minus',15),ic('square',12),ic('x',15))
    return '<div class="top">%s%s%s</div>'%(l,mid,r)

def statusbar(term=False, event='02:00 Proxyman stack started (schedule)', docker='running', wsl=True, containers=True, narrow=False):
    h='<div class="status">'
    h+='<span class="it"><i class="d"></i>Daemon running</span>'
    if not narrow: h+='<span class="it">Service: installed and running</span><span class="it">Kopia 0.17.0</span>'
    if containers:
        if docker=='running': h+='<span class="it"><i class="d"></i>Docker: desktop-linux · 5 running</span>'
        else: h+='<span class="it"><i class="d" style="background:var(--bad)"></i>Docker: desktop-linux · not running</span>'
    if wsl and not narrow: h+='<span class="it"><i class="d"></i>WSL: 1 running</span>'
    h+='<span class="it last"><i class="d" style="background:var(--info)"></i>%s</span>'%event
    h+='<span class="sp"></span>'
    if not narrow: h+='<span class="stb">%s Cheatsheet <kbd>Ctrl+Shift+/</kbd></span>'%ic('book-open',14)
    h+='<span class="stb%s">%s Terminal <kbd>Ctrl+`</kbd></span>'%(' on' if term else '',ic('square-terminal',14))
    return h+'</div>'

def window(main_html, sel='dashboard', search='Search', term=False, overlay='', event=None, width=None, collapsed=False, locked=False, **side):
    sb=sidebar(sel,collapsed=collapsed,**side)
    skw={k:v for k,v in side.items() if k in('docker','wsl','containers')}
    stat=statusbar(term, narrow=bool(width and width<1200), **({'event':event} if event else {}), **skw)
    wst=(' style="width:%dpx"'%width) if width else ''
    return ('<div class="scroll"><div class="win"%s>%s<div class="body">%s<div class="main">%s</div></div>%s%s</div></div>'
            %(wst,topbar(search,locked=locked,term=term,narrow=bool(width and width<1200)),sb,main_html,stat,overlay))
def panel(header, content, extra='', pc_style='', cls=''):
    return '<div class="panel %s"><div class="ph">%s</div><div class="pc"%s>%s</div>%s</div>'%(cls,header,(' style="%s"'%pc_style) if pc_style else '',content,extra)
def crumb(parts):
    h='<span class="crumb">'
    for i,p in enumerate(parts):
        if i<len(parts)-1: h+='<span class="link">%s</span>%s'%(p,ic('chevron-right',14))
        else: h+='<b>%s</b>'%p
    return h+'</span>'
def dtabs(items, sel, right=''):
    h='<div class="dtabs">'
    for it in items:
        lab,n=(it if isinstance(it,tuple) else (it,None))
        h+='<span class="dtab%s">%s%s</span>'%(' sel' if lab==sel else '',lab,(' <i>%s</i>'%n) if n is not None else '')
    return h+'<span class="sp"></span>%s</div>'%right
def modal(title, body, footer, w, x, y, icon=None, sub='', h=None):
    st='width:%dpx;left:%dpx;top:%dpx'%(w,x,y)+((';height:%dpx'%h) if h else '')
    return ('<div class="scrim"></div><div class="modal" style="%s"><div class="mh">%s<div><div class="h2">%s</div>%s</div><span class="sp"></span>%s</div>'
            '<div class="mb" style="flex:1;min-height:0">%s</div><div class="mf">%s</div></div>')%(st, ic(icon,20,style='color:var(--accent)') if icon else '', title, ('<div class="small t3">%s</div>'%sub) if sub else '', ib('x'), body, footer)
def fr(n,title,cap,html):
    return '<section class="fr" id="s%s"><h2><small>%02d</small>%s</h2><p class="cap">%s</p>%s</section>'%(n,n,title,cap,html)
