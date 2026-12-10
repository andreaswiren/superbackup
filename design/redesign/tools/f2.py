from icons import ic
from shell import *

def git_panel(narrow=False):
    hdr=('<span class="h2">Git</span><span class="small t3" style="margin-left:6px">Last scanned 12 minutes ago</span><span class="sp"></span>'
         '<span class="row small t2" style="margin-right:6px"><i class="tog on"></i>Only what is at risk</span>%s%s')%(
         '' if narrow else '<span class="row small t2" style="margin-right:6px"><i class="tog"></i>Ask each remote where it is</span>',btn('Scan now','refresh-cw','pri'))
    cols='grid-template-columns:20px minmax(0,1.1fr) 84px minmax(0,1.6fr) %s 60px'%('' if narrow else '56px 104px')
    def tr(st,name,branch,state,ahead,last,cls=''):
        extra='' if narrow else '<span class="num t2">%s</span><span class="small t3">%s</span>'%(ahead,last)
        return ('<div class="tr %s" style="%s;height:34px">%s<span class="el"><span class="strong">%s</span></span><span class="mono small t2">%s</span><span class="el t2">%s</span>%s'
                '<span class="row" style="gap:2px;justify-content:flex-end">%s%s</span></div>')%(cls,cols,st,name,branch,state,extra,ib('square-terminal','sm'+(' hov' if cls=='hov' else ''),14),ib('ellipsis','sm',14))
    th='<div class="tr th" style="%s"><span></span><span>Repository</span><span>Branch</span><span>State</span>%s<span></span></div>'%(cols,'' if narrow else '<span style="text-align:right">Ahead</span><span>Last commit</span>')
    rows=(tr(ic('octagon-x',16,'c-bad'),'dotfiles','master','No remote — this backup is the only other copy','—','12 Nov')
        + tr(ic('triangle-alert',16,'c-warn'),'superbackup','main','3 commits not pushed · 2 files changed','3','2 hours ago','hov')
        + tr(ic('triangle-alert',16,'c-warn'),'infra','main','Uncommitted changes in 4 files','0','yesterday')
        + tr(ic('circle-check',16,'c-ok'),'website','main','Committed and pushed','0','3 days ago')
        + tr(ic('circle-check',16,'c-ok'),'scripts','main','Committed and pushed','0','28 Nov'))
    tip='' if narrow else '<div class="tip" style="right:78px;top:120px">Open a terminal in C:\\Users\\Andreas\\workspace\\superbackup</div>'
    return panel(hdr,'<div class="tbl">%s%s</div>'%(th,rows),tip)

def dockbar(tabs, cheat_on=False):
    h='<div class="dockbar">'
    for label,sel,adm,icon in tabs:
        h+='<span class="tab%s%s">%s%s<span class="x">%s</span></span>'%(' sel' if sel else '',' adm' if adm else '',ic(icon,14,'sh' if adm else ''),label,ic('x',12))
    h+='<span class="ib sm on" style="margin-left:2px">%s</span><span class="sp"></span>'%ic('plus',15)
    h+=ib('columns-2','sm',15)+ib('rows-2','sm',15)+'<span class="vsep"></span>'+ib('search','sm',15)+ib('a-large-small','sm',16)+'<span class="vsep"></span>'
    h+=ib('book-open','sm on' if cheat_on else 'sm',15)+'<span class="vsep"></span>'+ib('maximize-2','sm',14)+ib('chevron-down','sm',16)
    return h+'</div>'
def pane(path, text, focus=False, adm=False, style=''):
    hd=('%s<b>Administrator</b><span>·</span>'%ic('shield-alert',14) if adm else '')
    return ('<div class="pane%s%s" style="%s"><div class="pane-h">%s<span>%s</span><span class="x">%s</span></div><div class="term">%s</div></div>'
            %(' focus' if focus else '',' adm' if adm else '',style,hd,path,ic('x',12),text))
PS='<span class="p">PS C:\\Users\\Andreas\\workspace\\superbackup&gt;</span> '
T_LEFT=('<span class="d">PowerShell 7.5.4</span>\n'
 +PS+'git status -sb\n<span class="g">## main</span>...<span class="r">origin/main</span> [ahead <span class="g">3</span>]\n <span class="r">M</span> crates/app/src/gui/theme.rs\n <span class="r">M</span> design/DESIGN_SYSTEM.md\n<span class="r">??</span> design/redesign/\n'
 +PS+'git log --oneline -3\n<span class="y">de24b14</span> The handover channel never bound on Linux or macOS\n<span class="y">72cc873</span> A test that only passes where it was written\n<span class="y">0132028</span> rustls 0.23.45, for RUSTSEC-2026-0285\n'
 +PS+'<i class="cur"></i>')
PA='<span class="p">PS C:\\Windows\\System32&gt;</span> '
T_ADM=('<span style="color:var(--bad-t)">Administrator terminal — commands here run with administrator rights.</span>\n<span class="d">PowerShell 7.5.4</span>\n'
 +PA+'Get-Service superbackup\n\n<span class="g">Status   Name               DisplayName</span>\n<span class="g">------   ----               -----------</span>\nRunning  superbackup        superbackup backup service\n\n'
 +PA+'Restart-Service superbackup<i class="cur"></i>')
def plus_menu():
    def mi(icon,label,kbd='',cls=''):
        return '<div class="mi %s">%s<span>%s</span>%s</div>'%(cls,ic(icon,15),label,('<kbd>%s</kbd>'%kbd) if kbd else '')
    return ('<div class="menu" style="left:286px;top:36px;width:292px">'
      +mi('terminal','PowerShell 7','Ctrl+Shift+T','hov')+mi('terminal','Windows PowerShell')+mi('square-chevron-right','Command Prompt')
      +'<div class="mh2">WSL</div>'+mi('server','WSL · Ubuntu')+mi('server','WSL · dev-ubuntu')
      +'<div class="msep"></div><div class="mh2" style="padding-top:4px;height:22px">Run as administrator — Windows asks first</div>'
      +mi('shield-alert','PowerShell 7 (Administrator)','','adm')+mi('shield-alert','Windows PowerShell (Administrator)','','adm')+mi('shield-alert','Command Prompt (Administrator)','','adm')
      +'</div>')
def terminal_frame():
    dock=('<div class="grip"><i></i></div><div class="dock" style="height:352px">%s<div class="tpanes">%s%s</div>%s</div>')%(
        dockbar([('PowerShell 7 · 2',True,True,'shield-alert'),('WSL · Ubuntu',False,False,'server')]),
        pane('C:\\Program Files\\PowerShell\\7\\pwsh.exe',T_LEFT,focus=True),
        pane('C:\\Program Files\\PowerShell\\7\\pwsh.exe',T_ADM,adm=True),plus_menu())
    return window(git_panel()+dock,'git','Search repositories',term=True)

# ---------- cheatsheet ----------
def ce(cmd,desc,hov=False,off=False):
    act=''
    if hov:
        act='<span class="act">%s%s</span>'%(ib('copy','sm',14),ib('corner-down-left','sm on',14))
    return '<div class="ce%s%s"><code>%s</code><small>%s</small>%s</div>'%(' hov' if hov else '',' off' if off else '',cmd,desc,act)
def cheat_head(sel, q=None, count=''):
    tabs=''.join('<span class="%s">%s</span>'%('sel' if t==sel else '',t) for t in ('git','gh','gt'))
    if q:
        s='<div class="inp foc">%s<span>%s</span><span class="sp"></span><span class="small t3">%s</span>%s</div>'%(ic('search',14),q,count,ic('x',14))
    else:
        s='<div class="inp">%s<span class="ph-t">Search %s commands</span></div>'%(ic('search',14),sel)
    return ('<div class="chh">%s<span class="h2">Cheatsheet</span><span class="sp"></span>%s</div><div class="cht"><div class="seg">%s</div>%s</div>')%(ic('book-open',18,'c-acc'),ib('x'),tabs,s)
def cheat_git_search():
    m=lambda s: s.replace('stash','<mark>stash</mark>')
    lst=('<div class="cg">Stash<span>6</span></div>'
      +ce(m('git stash'),'Shelve uncommitted changes and get a clean tree.')
      +ce(m('git stash -u'),'The same, including files git is not tracking yet.',hov=True)
      +ce(m('git stash list'),'Show everything that is shelved.')
      +ce(m('git stash pop'),'Bring the newest shelf back and remove it from the list.')
      +ce(m('git stash apply stash@{1}'),'Bring a specific shelf back and keep it in the list.')
      +ce(m('git stash drop stash@{0}'),'Delete one shelf. This cannot be undone.')
      +'<div class="cg">Branches<span>1</span></div>'
      +ce(m('git stash branch &lt;name&gt;'),'Start a new branch from the commit a shelf was made on.')
      +'<div class="cg">Undo<span>1</span></div>'
      +ce(m('git checkout stash@{0} -- &lt;file&gt;'),'Take one file out of a shelf without applying the rest.'))
    tip='<div class="tip" style="right:14px;top:268px">Insert into terminal — does not run it <kbd style="margin-left:6px">Enter</kbd></div>'
    foot='<div class="st" style="height:30px;flex:none;display:flex;align-items:center;gap:8px;padding:0 14px;font-size:12px;color:var(--t3);border-top:1px solid var(--b-subtle)"><span>Click an entry to copy it ·</span>%s<span>inserts it at the prompt</span></div>'%ic('corner-down-left',12)
    return '<div class="cheat">%s<div class="lst">%s</div>%s%s</div>'%(cheat_head('git','stash','8 of 86'),lst,foot,tip)
PU='<span class="g">andreas@AWPC34</span>:<span class="b">~/workspace/infra</span>$ '
def cheat_frame():
    t1=(PS+'git status -sb\n<span class="g">## main</span>...<span class="r">origin/main</span> [ahead <span class="g">3</span>]\n <span class="r">M</span> crates/app/src/gui/theme.rs\n<span class="r">??</span> design/redesign/\n'
        +PS+'<span class="ins">git stash -u</span><i class="cur"></i>')
    t2=(PU+'git fetch --all --prune\nFetching origin\n'+PU+'<i class="cur" style="background:var(--t3)"></i>')
    dock=('<div class="grip"><i></i></div><div class="dock" style="height:352px">%s<div class="tpanes stack">%s%s</div></div>')%(
        dockbar([('PowerShell 7',True,False,'terminal'),('WSL · Ubuntu',False,False,'server')],cheat_on=True),
        pane('C:\\Program Files\\PowerShell\\7\\pwsh.exe',t1,focus=True,style='flex:1.25'),
        pane('wsl.exe -d Ubuntu',t2))
    return window(git_panel(narrow=True)+dock,'git','Search repositories',term=True,cheat=True,cheat_html=cheat_git_search())

def cheat_states():
    gh_list=('<div class="cg">Sign in<span>3</span></div>'+ce('gh auth login','Sign in to GitHub in the browser.',off=True)+ce('gh auth status','Show which account is signed in.',off=True)
      +'<div class="cg">Pull requests<span>9</span></div>'+ce('gh pr create --fill','Open a pull request from the current branch.',off=True)+ce('gh pr checkout &lt;number&gt;','Check a pull request out locally.',off=True)+ce('gh pr status','Pull requests that involve you.',off=True))
    gh=('<div class="cheat" style="margin:0;height:600px">%s<div class="inst"><div class="row">%s<span class="h3">GitHub CLI is not installed</span></div>'
        '<p>gh commands will not work in a terminal until it is. Windows Package Manager can install it:</p>'
        '<div class="cmd">winget install --id GitHub.cli -e</div>'
        '<div class="row">%s%s</div><div class="help" style="margin:0">Opens a terminal tab and runs the command above, so you can watch it. Windows may ask for permission.</div></div><div class="lst">%s</div></div>')%(
        cheat_head('gh'),ic('package',18,'c-warn'),btn('Install with winget','download','pri'),btn('Copy','copy','ghost'),gh_list)
    gt_list=('<div class="cg">Sign in<span>3</span></div>'+ce('gt auth login','Add a Gitea server and sign in.',off=True)+ce('gt auth status','Show the servers you are signed in to.',off=True)
      +'<div class="cg">Pull requests<span>8</span></div>'+ce('gt pr create','Open a pull request from the current branch.',off=True))
    note='<div class="note">%s<span>gt is Gitea’s official command line client. It replaces tea, which Gitea has archived.</span></div>'%ic('info',14)
    gt=('<div class="cheat" style="margin:0;height:600px">%s%s<div class="inst"><div class="row">%s<span class="h3">Gitea CLI (gt) is not installed</span></div>'
        '<p>gt is not in winget. superbackup can download the official Windows build from gitea.com, check it against the checksums published with the release, and put it where its terminals can find it.</p>'
        '<div class="kv"><span>Source</span><span class="mono">gitea.com/gitea/cli</span><span>Version</span><span class="mono">2.1.0 · Windows x64</span><span>Saved to</span><span class="mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">%%LOCALAPPDATA%%\\superbackup\\bin\\gt.exe</span></div>'
        '<div class="row">%s%s</div><div class="help" style="margin:0">Nothing is installed if the checksum does not match.</div></div><div class="lst">%s</div></div>')%(
        cheat_head('gt'),note,ic('package',18,'c-warn'),btn('Download gt','download','pri'),btn('Release page','external-link','ghost'),gt_list)
    gt_done_list=('<div class="cg">Sign in<span>3</span></div>'+ce('gt auth login','Add a Gitea server and sign in.',hov=True)+ce('gt auth status','Show the servers you are signed in to.')
      +'<div class="cg">Pull requests<span>8</span></div>'+ce('gt pr create','Open a pull request from the current branch.')+ce('gt pr list','Open pull requests in this repository.')+ce('gt pr checkout &lt;number&gt;','Check a pull request out locally.'))
    gt2=('<div class="cheat" style="margin:0;height:600px">%s%s<div class="inst" style="border-color:var(--ok)"><div class="row">%s<span class="h3">gt 2.1.0 is installed</span></div>'
        '<div class="kv"><span>Download</span><span>14.2 MB from gitea.com</span><span>Checksum</span><span class="row" style="gap:6px">%s SHA-256 matches the release’s checksum file</span><span>Saved to</span><span class="mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">%%LOCALAPPDATA%%\\superbackup\\bin\\gt.exe</span></div>'
        '<div class="help" style="margin:0">New terminals find it straight away. Sign in once with <span class="mono">gt auth login</span>.</div></div><div class="lst">%s</div></div>')%(
        cheat_head('gt'),note,ic('circle-check',18,'c-ok'),ic('shield-check',14,'c-ok'),gt_done_list)
    def wrap(cap,html): return '<div style="width:340px"><p class="scap">%s</p>%s</div>'%(cap,html)
    return '<div class="scroll"><div class="states" style="flex-wrap:nowrap;width:max-content">%s%s%s</div></div>'%(
        wrap('gh tab — not installed: winget',gh),wrap('gt tab — not installed: verified download',gt),wrap('gt tab — after the download',gt2))
