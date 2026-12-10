import json
from icons import ic, mark
from shell import *
from derive import THEMES, derive, cr
from css_gen import CUSTOM

def mini(): return '<div class="mini"><div class="ms"><i></i><i class="s"></i><i></i><i></i></div><div class="mp"><b></b><u></u><em></em></div></div>'
def tcard(tid,name,sel=False,cls=''):
    return '<div class="tcard %s%s"><div class="t-%s">%s</div><div class="nm">%s%s</div></div>'%(cls,' sel' if sel else '',tid,mini(),name,ic('check',14) if sel else '')
def subnav(sel):
    items=[('General','sliders-horizontal'),('Appearance','palette'),('Security','shield'),('Bandwidth','gauge'),('Terminal','square-terminal'),('Kopia','archive')]
    return '<div class="subnav">%s</div>'%''.join('<div class="nav%s">%s<span>%s</span></div>'%(' sel' if n==sel else '',ic(i),n) for n,i in items)
def appearance():
    darks=[t for t in THEMES['themes'] if t['dark']]; lights=[t for t in THEMES['themes'] if not t['dark']]
    hdr='<span class="h2">Settings</span><span class="sp"></span><span class="small t3">Changes apply immediately</span>'
    mode=('<div class="setc"><div class="hd">%s<div><div class="strong">Mode</div><div class="ds">System follows Windows and switches between your two choices below. Windows is dark right now.</div></div><span class="sp"></span>'
          '<span class="seg"><span>%s Light</span><span>%s Dark</span><span class="sel">%s System</span></span></div></div>')%(ic('contrast',18),ic('sun',14),ic('moon',14),ic('monitor',14))
    dk=('<div class="setc"><div class="hd">%s<div><div class="strong">Dark theme</div><div class="ds">Used when the mode is Dark, or System while Windows is dark.</div></div><span class="sp"></span>%s</div><div class="tcards">%s</div></div>')%(
        ic('moon',18),bdg('info','In use now','circle-dot'),''.join(tcard(t['id'],t['name'],t['id']=='graphite') for t in darks))
    lt=('<div class="setc"><div class="hd">%s<div><div class="strong">Light theme</div><div class="ds">Used when the mode is Light, or System while Windows is light.</div></div></div><div class="tcards">%s</div></div>')%(
        ic('sun',18),''.join(tcard(t['id'],t['name'],t['id']=='paper') for t in lights))
    yours=('<div class="setc"><div class="hd">%s<div><div class="strong">Your themes</div><div class="ds">Copies you have changed. A dark one can be chosen as the dark theme, a light one as the light theme.</div></div><span class="sp"></span>%s%s</div>'
        '<div class="tcards">%s<div class="tcard add" style="width:120px">%s<span>New theme…</span></div></div></div>')%(
        ic('swatch-book',18),btn('Import theme file…','upload','sm'),btn('Open themes folder','folder-open','ghost sm'),
        '<div class="tcard"><div class="t-custom">%s</div><div class="nm">%s Graphite Warm<span class="ib sm" style="margin-left:auto;width:20px;height:20px">%s</span></div></div>'%(mini(),ic('moon',12,'c-t3'),ic('pencil',12)),
        ic('plus',18))
    sw=''.join('<i class="sw" style="background:%s" title="%s"></i>'%(a['dark'],a['name']) for a in THEMES['accents'])
    acc=('<div class="setc"><div class="hd">%s<div><div class="strong">Accent colour</div><div class="ds">Selection, focus and buttons. Overrides the theme’s own accent in every theme until you set it back.</div></div></div>'
         '<div class="sws"><i class="sw auto sel"></i>%s<i class="sw pick">%s</i><span class="small t2" style="margin-left:8px">Theme default — <span style="color:var(--t1)">Copper</span></span></div></div>')%(ic('droplet',18),sw,ic('pipette',14))
    body='<div class="row" style="align-items:stretch;flex:1;min-height:0;gap:0">%s<div style="flex:1;min-width:0">%s%s%s%s</div></div>'%(subnav('Appearance'),mode,dk,lt+yours,acc)
    return window(panel(hdr,body),'settings','Search settings')

def editor():
    hdr=('<span class="crumb">%s<span>Settings</span>%s<span>Appearance</span>%s<b>Edit theme</b></span><span class="sp"></span>%s%s%s<span class="vsep"></span>%s%s')%(
        ib('arrow-left','sm'),ic('chevron-right',12),ic('chevron-right',12),btn('Delete','trash-2','dghost'),btn('Import…','upload','ghost'),btn('Export…','download','ghost'),btn('Cancel'),btn('Save theme','check','pri'))
    labels={'shell':'Window shell, sidebar','canvas':'Content panel','surface':'Cards, tables','raised':'Buttons, menus','border':'Hairlines','text':'Body text','text_muted':'Labels, timestamps',
            'accent':'Selection, focus, buttons','success':'Succeeded','warning':'Warnings','danger':'Failed, destructive','info':'Running, information'}
    rows=''
    for k in ['shell','canvas','surface','raised','border','text','text_muted','accent','success','warning','danger','info']:
        act=k=='accent'
        rows+=('<div class="seedrow%s"><i class="swq" style="background:%s"></i><span class="mono small">%s</span><span class="small t3">%s</span>'
               '<span class="inp mono small" style="height:26px%s">%s</span>%s</div>')%(' act' if act else '',CUSTOM[k],k,labels[k],';border:2px solid var(--focus);padding:0 9px' if act else '',CUSTOM[k],ib('rotate-ccw','sm',13))
    picker=('<div class="picker" style="left:242px;top:466px"><div class="sv"><i style="left:150px;top:14px"></i></div><div class="hue"><i style="left:27px"></i></div>'
            '<div class="row"><i class="swq" style="width:26px;height:26px;border-radius:6px;background:%s;border:1px solid var(--b-control)"></i><span class="inp mono small" style="height:26px;flex:1">%s</span></div>'
            '<div class="small t2">On buttons: dark text, %.1f : 1</div></div>')%(CUSTOM['accent'],CUSTOM['accent'],cr('#111111',CUSTOM['accent']))
    form=('<div style="width:470px;flex:none;display:flex;flex-direction:column;gap:12px">'
      '<div class="row" style="gap:12px"><div style="flex:1"><div class="lbl">Name</div><div class="inp">Graphite Warm</div></div><div><div class="lbl">Kind</div><span class="seg"><span>%s Light</span><span class="sel">%s Dark</span></span></div></div>'
      '<div class="small t3" style="margin-top:-6px">Copied from Graphite · saved as graphite-warm.json in the themes folder</div>'
      '<div class="setc" style="padding:8px 16px"><div class="row" style="height:28px"><span class="micro">12 seed colours — everything else is worked out from these</span></div>%s</div></div>')%(ic('sun',14),ic('moon',14),rows)
    T=derive(CUSTOM,True)
    def chk(ok,label,val,warn=False):
        return '<div class="chkrow">%s<span>%s</span><span class="v">%s</span></div>'%(ic('triangle-alert' if warn else 'circle-check',14,'c-warn' if warn else 'c-ok'),label,val)
    checks=('<div class="setc" style="margin-top:12px"><div class="row"><span class="strong">Readability</span><span class="sp"></span>%s</div><div style="margin-top:6px;display:grid;grid-template-columns:1fr 1fr;gap:0 28px">%s%s%s%s%s%s</div>'
            '<div class="help">A colour that would be too faint is nudged toward the text colour when the theme is built, and the row says so. A theme can always be saved.</div></div>')%(
        bdg('ok','All checks pass'),
        chk(1,'Body text on cards','%.1f : 1'%cr(T['text_primary'],T['bg_surface'])),chk(1,'Labels on buttons','%.1f : 1'%cr(T['text_muted'],T['bg_raised'])),
        chk(1,'Control outlines','%.1f : 1'%cr(T['border_control'],T['bg_surface'])),chk(1,'Accent as text','%.1f : 1'%cr(T['accent'],T['bg_surface'])),
        chk(1,'Text on accent buttons','%.1f : 1'%cr(T['text_oncolor'],T['accent_fill'])),chk(1,'Status marks','%.1f : 1 or better'%min(cr(T[s]['mark'],T['bg_surface']) for s in ('success','warning','danger','info'))))
    prev=('<div style="flex:1;min-width:0"><div class="row" style="height:28px"><span class="micro">Live preview</span><span class="sp"></span><span class="small t3">Updates as you pick</span></div>'
          '<div class="t-custom">%s</div>%s</div>')%(frag(inner_only=True,w='100%',h=330),checks)
    return window(panel(hdr,'<div class="row" style="gap:24px;align-items:flex-start;flex:1;min-height:0">%s%s</div>'%(form,prev),picker),'settings','Search settings')

def frag(inner_only=False,w='456px',h=236):
    side=('<div class="side" style="width:150px"><div class="nav sel">%s<span>Dashboard</span></div><div class="navh">Backup</div><div class="nav">%s<span>Jobs</span></div>'
          '<div class="nav">%s<span>Restore</span></div><div class="nav">%s<span>Activity</span><i class="dot"></i></div></div>')%(ic('layout-dashboard'),ic('repeat'),ic('history'),ic('list'))
    card=('<div class="card" style="padding:12px 14px"><div class="row"><span class="h3">Workspace</span>%s<span class="sp"></span>%s</div>'
          '<div class="bar" style="margin:10px 0 8px"><i style="width:68%%"></i></div><div class="row"><span class="mono small t2">18 GB of 27 GB</span><span class="sp"></span><span class="small t3">3m left</span></div></div>'
          '<div class="row" style="margin-top:10px">%s%s<span class="sp"></span><span class="small link">Open</span></div>')%(bdg('info','Running'),btn('Stop','square','sm'),bdg('ok','Succeeded'),bdg('warn','Warnings'))
    top='<div class="top"><div class="l"><span class="brand">%s superbackup</span></div><div class="r"><span class="wc">%s</span><span class="wc">%s</span></div></div>'%(mark(15),ic('minus',15),ic('x',15))
    body='%s<div class="body">%s<div class="main"><div class="panel"><div class="ph"><span class="h2">Dashboard</span><span class="sp"></span>%s</div><div class="pc">%s</div></div></div></div>'%(top,side,btn('Back up now','play','pri sm'),card)
    return '<div class="frag" style="width:%s;height:%dpx">%s</div>'%(w,h,body)
TAG={'graphite':'the default; pure neutral gray, copper accent','ash':'softer, lighter gray; sand accent','carbon':'true black for OLED','umber':'warm brown-gray; terracotta accent','plum':'aubergine tint; orchid accent','slate':'the previous blue-tinted look','contrast':'high contrast; text at 7:1','paper':'neutral light; dark copper accent','sand':'warm cream; rust accent','sage':'gray-green; deep green accent'}
def strip():
    out=''
    for t in THEMES['themes']:
        kind='dark' if t['dark'] else 'light'
        out+='<div><p class="fragcap">%s <span>%s · %s</span></p><div class="t-%s">%s</div></div>'%(t['name'],kind,TAG[t['id']],t['id'],frag())
    return '<div class="strip">%s</div>'%out

def locked():
    def run(icon,cls,name,status,when):
        return '<div class="runrow">%s<span>%s</span><span class="small %s">%s</span><span class="sp"></span><span class="mono small t3">%s</span></div>'%(ic(icon,16,cls),name,cls,status,when)
    card=('<div class="lockcard"><div class="row" style="gap:14px"><span class="lockico">%s</span><div><div class="display">AWPC34</div><div class="t2">Locked</div></div></div>'
      '<p class="t2" style="margin:18px 0 16px">Enter your master passphrase to use superbackup. Scheduled backups do not run while it is locked.</p>'
      '<div class="lbl">Master passphrase</div><div class="inp foc" style="height:36px"><span class="mono" style="letter-spacing:2px">••••••••••••••</span><span class="sp"></span>%s</div>'
      '<div class="row" style="margin:14px 0 16px"><i class="chk"></i><span>Remember until I sign out</span></div>'
      '<span class="btn pri lg" style="justify-content:center">Unlock</span><span class="btn ghost" style="justify-content:center;margin-top:6px">%s Use a passkey</span>'
      '<p class="small t3" style="margin:14px 0 0">There is no way to recover a lost master passphrase. If you have a recovery sheet, this is the moment for it.</p></div>')%(ic('lock',22),ic('eye',16),ic('key-round',16))
    recent=('<div class="lockcard" style="width:340px;padding:18px 20px 10px"><div class="row" style="margin-bottom:6px"><span class="h3">Recent backups</span><span class="sp"></span><span class="small t3">shown while locked</span></div>%s%s%s%s%s</div>')%(
        run('octagon-x','c-bad','Workspace','Failed','6 hours ago'),run('circle-check','c-ok','Documents','Succeeded','9 hours ago'),run('circle-check','c-ok','Workspace','Succeeded','yesterday 00:30'),
        run('triangle-alert','c-warn','Photos','Warnings','Sun 03:30'),run('circle-check','c-ok','Documents','Succeeded','Sun 18:00'))
    return ('<div class="scroll"><div class="win">%s<div class="lockwrap">%s%s</div>%s</div></div>')%(topbar(bare=True),card,recent,statusbar(locked=True,event='Locked at 00:41 after 30 minutes idle'))

def gconn(state):
    if state==1:
        inner=('<div class="in"><div class="row" style="gap:12px">%s<span class="small t2">Opens your browser at accounts.google.com. superbackup never sees your Google password.</span></div></div>')%btn('Sign in with Google','log-in','')
    elif state==2:
        inner=('<div class="in"><div class="row" style="gap:12px">%s<div><div class="strong">Waiting for Google…</div><div class="small t2">Finish signing in in your browser. This window carries on by itself.</div></div><span class="sp"></span>%s</div>'
               '<div class="row small" style="margin-top:10px;gap:14px"><span class="t3">Browser did not open?</span><span class="link">Copy the sign-in link</span><span class="sp"></span><span class="mono t3">gives up in 4:32</span></div></div>')%(ic('loader-circle',22,'spin'),btn('Cancel'))
    else:
        inner=('<div class="in"><div class="row" style="gap:12px"><span class="acct">A</span><div><div class="row" style="gap:6px"><span class="strong">Signed in as andreas@example.com</span>%s</div><div class="small t2">Google account · signed in just now</div></div><span class="sp"></span>%s%s</div>'
               '<div class="hr" style="margin:12px 0"></div>'
               '<div class="row" style="gap:10px">%s<div><div>Folder <span class="mono" style="font-size:13px">My Drive › Superbackup › AWPC34</span></div><div class="small t2">Created by superbackup just now. Backups for this machine go here.</div></div><span class="sp"></span><span class="small link row" style="gap:4px">Open in browser %s</span></div>'
               '<div class="row" style="gap:10px;margin-top:12px;align-items:flex-start">%s<div class="small t2" style="max-width:520px"><span style="color:var(--t1)">superbackup can only see files and folders it created itself.</span> It cannot read, change or delete anything else in your Google Drive. Google calls this permission “See, edit, create and delete only the specific Google Drive files you use with this app”.</div></div></div>')%(
               ic('circle-check',15,'c-ok'),btn('Switch account',None,'ghost sm'),btn('Sign out',None,'sm'),ic('folder',18,'i-folder'),ic('external-link',12),ic('shield-check',18,'c-ok'))
    disc='<div class="row small t2" style="margin-top:10px;gap:6px">%s<span>Use my own Google client ID</span><span class="t3">— for organisations that require their own OAuth app</span></div>'%ic('chevron-right',14)
    return ('<div class="conn"><div class="o"><i class="rad on" style="margin-top:2px"></i><div style="flex:1;min-width:0"><div class="row"><span class="strong">Sign in with Google</span>%s</div>'
            '<div class="small t2">superbackup writes to your Drive directly. Nothing else needs to be installed.</div>%s%s</div></div>'
            '<div class="o"><i class="rad" style="margin-top:2px"></i><div><div class="strong">Google Drive for Desktop folder</div><div class="small t2">Use the folder Google’s own app keeps in sync on this machine (for example G:\\My Drive). No sign-in here; Google’s app does the uploading.</div></div></div></div>')%(
            '<span class="bdg neu" style="margin-left:4px">Recommended</span>',inner,disc)
def google():
    hdr=('<span class="crumb">%s<span>Destinations</span>%s<b>New destination</b></span><span class="sp"></span>%s%s')%(ib('arrow-left','sm'),ic('chevron-right',12),btn('Cancel'),btn('Save destination','check','pri'))
    kinds=''.join('<div class="kind%s">%s<span>%s</span></div>'%(' sel' if s else '',ic(i,18),n) for n,i,s in
        [('Local repository','hard-drive',0),('OneDrive','cloud',0),('Google Drive','cloud',1),('S3-compatible','database',0),('Folder mirror','folder-sync',0)])
    form=('<div style="width:760px;display:flex;flex-direction:column;gap:16px">'
      '<div><div class="lbl">Kind</div><div class="kinds">%s</div></div>'
      '<div class="row" style="gap:16px;align-items:flex-start"><div style="width:320px"><div class="lbl">Name</div><div class="inp">Google Drive</div></div>'
      '<div style="flex:1"><div class="lbl">Used by</div><div class="row" style="height:30px"><span class="small t3">No job yet — add it to a job after saving.</span></div></div></div>'
      '<div><div class="lbl">How to connect</div>%s</div>'
      '<div><div class="lbl">Encryption</div><div class="row" style="gap:12px">%s<span class="small t2" style="max-width:520px">Everything is encrypted on this machine before it is uploaded. Google stores bytes it cannot read. You will be shown the repository passphrase to write down after saving.</span></div></div>'
      '<div class="row">%s<span class="row small" style="gap:6px;color:var(--ok-t)">%s Wrote and read back a 1 MB test file in 2.1 s</span></div></div>')%(
        kinds,gconn(3),ic('lock',18,'c-t2'),btn('Test connection','plug-zap'),ic('circle-check',14,'c-ok'))
    return window(panel(hdr,form,pc_style='padding-top:8px'),'destinations','Search destinations',event='00:52 Signed in to Google Drive')
def google_states():
    return ('<p class="sub">The two states before it — same card, real size</p><div class="scroll"><div class="states" style="flex-wrap:nowrap;width:max-content">'
            '<div style="width:700px"><p class="scap">1 · Before: one button</p><div class="standalone">%s</div></div>'
            '<div style="width:700px"><p class="scap">2 · While the browser is open: waiting, with a way out</p><div class="standalone">%s</div></div></div></div>')%(gconn(1),gconn(2))
