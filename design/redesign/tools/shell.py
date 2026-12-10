from icons import ic, mark

def sidebar(sel, compact=False):
    h='<div class="side">'
    if not compact:
        h+='<div class="host"><b>AWPC34</b><span>a3f9c2d1</span></div>'
    def item(k,label,icon,extra=''):
        return '<div class="nav%s">%s<span>%s</span>%s</div>'%(' sel' if k==sel else '',ic(icon),label,extra)
    h+=item('dashboard','Dashboard','layout-dashboard')
    h+='<div class="navh">Backup</div>'
    h+=item('jobs','Jobs','repeat')
    h+=item('destinations','Destinations','hard-drive')
    if not compact:
        h+=item('providers','Storage providers','key-round')
    h+=item('restore','Restore','history')
    if not compact:
        h+=item('activity','Activity','list','<i class="dot"></i>')
        h+='<div class="navh">Developer</div>'
        h+=item('git','Git','git-branch','<span class="cnt">3</span>')
        h+=item('credentials','Credentials','key-square')
        h+='<div class="grow"></div>'
        h+=item('settings','Settings','settings')
        h+=item('about','About','info')
    return h+'</div>'
def topbar(search='Search jobs', locked=False, bare=False):
    l='<div class="l"><span class="brand">%s superbackup</span>'%mark(15)
    if not bare: l+='<span class="ib">%s</span>'%ic('panel-left')
    l+='</div>'
    mid='' if bare else '<div class="srch">%s<span>%s</span><kbd>Ctrl+F</kbd></div>'%(ic('search',14),search)
    v='' if bare else '<span class="vault">%s Unlocked · locks in 30 min</span>'%ic('lock-open',14)
    r='<div class="r">%s<span class="wc">%s</span><span class="wc">%s</span><span class="wc">%s</span></div>'%(v,ic('minus',15),ic('square',12),ic('x',15))
    return '<div class="top">%s%s%s</div>'%(l,mid,r)
def statusbar(term=False, cheat=False, event='00:33 Workspace started (schedule)', locked=False):
    h='<div class="status">'
    h+='<span class="it"><i class="d"></i>Daemon running</span><span class="it">Service: installed and running</span><span class="it">superbackup 0.12.0</span><span class="it">Kopia 0.17.0</span>'
    h+='<span class="it last"><i class="d" style="background:var(--info)"></i>%s</span>'%event
    h+='<span class="sp"></span>'
    if not locked:
        h+='<span class="stb%s">%s Cheatsheet <kbd>Ctrl+Shift+/</kbd></span>'%(' on' if cheat else '',ic('book-open',14))
        h+='<span class="stb%s">%s Terminal <kbd>Ctrl+`</kbd></span>'%(' on' if term else '',ic('square-terminal',14))
    return h+'</div>'
def window(main_html, sel='dashboard', search='Search jobs', term=False, cheat=False, cheat_html='', overlay='', event='00:33 Workspace started (schedule)'):
    main_cls='main' 
    return ('<div class="scroll"><div class="win">%s<div class="body">%s<div class="main"%s>%s</div>%s</div>%s%s</div></div>'
            %(topbar(search),sidebar(sel),' style="padding-right:8px"' if cheat_html else '',main_html,cheat_html,statusbar(term,cheat,event),overlay))
def panel(header, content, extra='', pc_style=''):
    return '<div class="panel"><div class="ph">%s</div><div class="pc"%s>%s</div>%s</div>'%(header,(' style="%s"'%pc_style) if pc_style else '',content,extra)
def btn(label, icon=None, cls='', kbd=None):
    return '<span class="btn %s">%s%s%s</span>'%(cls, ic(icon,16 if 'sm' not in cls else 14) if icon else '', label, (' <kbd style="border:0;padding:0;color:inherit;opacity:.7">%s</kbd>'%kbd) if kbd else '')
def ib(icon, cls='', size=16, title=''):
    return '<span class="ib %s"%s>%s</span>'%(cls,(' title="%s"'%title) if title else '',ic(icon,size))
def bdg(kind,label,icon=None):
    icons={'ok':'circle-check','warn':'triangle-alert','bad':'octagon-x','info':'refresh-cw','neu':None}
    i=icon if icon is not None else icons[kind]
    return '<span class="bdg %s">%s%s</span>'%(kind, ic(i,14) if i else '', label)
