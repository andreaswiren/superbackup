from sb import *

def sech(title, n=None, right='', sub=''):
    return '<div class="sech"><span class="h2">%s</span>%s%s<span class="sp"></span>%s</div>'%(title, pill(n) if n is not None else '', ('<span class="small t3">%s</span>'%sub) if sub else '', right)

# ---------------------------------------------------------------- 1 dashboard
def jobcard(name, icon, kind, sub, chips, status=('ok','Succeeded')):
    col={'ok':'ok','info':'info','warn':'warn'}[status[0]]
    return ('<div class="jc"><i class="bar-l" style="background:var(--%s)"></i><div class="row">%s<span class="h2">%s</span>%s<span class="sp"></span>%s</div>'
            '<div class="small t3 el">%s</div><div class="row" style="margin-top:auto">%s<span class="sp"></span><span class="small t3">%s</span></div></div>')%(
            col, ic(icon,16,style='color:var(--t2)'), name, bdg(*status), ib('ellipsis','sm'), sub, ''.join(chips), kind)
def cov(icon, label, big, sub, pct, warn=False):
    return ('<div class="cov"><span class="icb" style="width:34px;height:34px;border-radius:8px">%s</span><div style="min-width:0;flex:1"><div class="row" style="gap:8px"><span class="micro">%s</span><span class="sp"></span><span class="big mono">%s</span></div>'
            '<div class="bar" style="margin:5px 0 5px"><i style="width:%d%%;background:var(--%s)"></i></div><div class="small %s el">%s</div></div></div>')%(ic(icon,18),label,big,pct,'ok' if not warn else 'warn','t2',sub)
def dashboard():
    od=chip('OneDrive','cloud'); sj=chip('StorJ','database')
    top=('<div class="row" style="gap:12px;align-items:stretch;flex:none">'
      '<div class="card row" style="flex:1;gap:14px;height:84px">%s<div><div class="h2">All backed up</div><div class="small t2">4 jobs · last run finished 02:04 today</div></div></div>'
      '<div class="card" style="flex:1;height:84px;padding:12px 16px"><div class="micro">Next scheduled run</div><div class="h2" style="margin-top:2px">in 5 hours</div><div class="small t2">Workspace · tomorrow 00:30</div></div>'
      '<div class="card row" style="flex:1;height:84px;gap:18px;padding:12px 16px"><div><div class="micro">Last 7 days</div><div class="row" style="gap:4px;align-items:flex-end;height:30px;margin-top:4px">%s</div></div><div><div class="h2 mono">9.6 GB</div><div class="small t2">22 runs, 1 failed</div></div></div></div>')%(
      ic('shield-check',30,style='color:var(--ok)'),
      ''.join('<i style="width:10px;height:%dpx;border-radius:2px;background:var(--%s);display:block"></i>'%(h,c) for h,c in [(12,'ok'),(20,'ok'),(18,'ok'),(26,'bad'),(16,'ok'),(24,'ok'),(22,'ok')]))
    covs=('<div class="row" style="gap:12px;flex:none">%s%s%s%s</div>')%(
      cov('folder','Folders','2 jobs','Workspace · Keys',100),
      cov('container','Containers','4 of 6','pg-scratch, node-build: in no job',67,True),
      cov('database','Volumes','4 of 10','6 in no job · 2.2 GB',40,True),
      cov('square-terminal','WSL','1 of 2','proxyman-dev: never backed up',50,True))
    jobs=('<div style="display:grid;grid-template-columns:1fr 1fr;gap:12px;flex:none">%s%s%s%s</div>')%(
      jobcard('Workspace','folder','Folders','C:\\Users\\Andreas\\workspace · daily at 00:30 · last run today 00:34',[od,sj]),
      jobcard('Proxyman stack','container','Containers','Compose project proxyman · 4 containers, 3 volumes · daily at 02:00',[od,sj]),
      jobcard('Ubuntu (WSL)','square-terminal','WSL distribution','Whole distribution · 31.2 GB · Sundays at 03:00 · last run 6 Dec',[sj]),
      jobcard('Keys','key-square','Folders','4 SSH keys, sealed · daily at 01:00 · last run today 01:00',[od,sj]))
    def ev(t,icon,cls,txt,r=''):
        return '<div class="runrow" style="height:34px">%s<span class="mono small t3" style="width:86px;flex:none">%s</span><span class="el">%s</span><span class="sp"></span><span class="mono small t2">%s</span></div>'%(ic(icon,15,cls),t,txt,r)
    act=('<div class="card" style="padding:4px 14px;flex:none">%s%s%s%s</div>')%(
      ev('Today 02:04','circle-check','c-ok','<b class="strong">Proxyman stack</b> finished — 4 containers, 3 volumes; proxyman-dev-1 was stopped for 38 s','1.2 GB'),
      ev('Today 01:00','circle-check','c-ok','<b class="strong">Keys</b> finished — nothing changed','0 B'),
      ev('Today 00:34','circle-check','c-ok','<b class="strong">Workspace</b> finished — 1,204 files changed','842 MB'),
      ev('Sun 03:41','circle-check','c-ok','<b class="strong">Ubuntu (WSL)</b> finished — Ubuntu was stopped for 7 min 12 s and started again','3.1 GB'))
    c=top+sech('Protected on this PC',sub='how much of each kind is in at least one job')+covs+sech('Jobs',4,btn('New job…','plus','ghost sm'))+jobs+sech('Recent activity',right='<span class="small link">Open Activity</span>')+act
    hdr='<span class="h2">Dashboard</span><span class="sp"></span>%s%s'%(btn('Back up now','play','pri'),ib('ellipsis'))
    return window(panel(hdr,c),'dashboard','Search jobs, containers, settings…')

# ---------------------------------------------------------------- 2 containers list
CCOLS='20px minmax(0,1.2fr) minmax(0,1.6fr) 128px 112px 96px 108px 146px'
def crow(sel,name,cid,image,state,ports,vols,last,running=True,cls=''):
    acts='<span class="ras">%s%s%s%s%s</span>'%(
        ra('square','Stop') if running else ra('play','Start','go'), ra('rotate-cw','Restart','' if running else 'off'), ra('scroll-text','Logs'),
        ra('square-terminal','Open terminal — docker exec -it %s sh'%name,'' if running else 'off'), ra('archive','Back up…','acc'))
    lastc=('<span class="small t2">%s</span>'%last) if last!='Never' else '<span class="small c-warn">Never</span>'
    return ([chk(sel),'<span class="nm"><b class="link" title="%s">%s</b></span>'%(cid,name),
             '<span class="mono t2 el">%s</span>'%image, state, '<span class="mono t2 el">%s</span>'%ports,
             '<span class="mono t2">%s</span>'%vols, lastc, acts], ('sel ' if sel else '')+cls)
def grp(label, n, right=''):
    return '<div class="tr grp" style="grid-template-columns:20px auto 1fr">%s<span class="row" style="gap:8px"><b class="strong" style="color:var(--t1)">%s</b>%s</span><span class="row small t3" style="gap:8px;justify-content:flex-end;min-width:0">%s</span></div>'%(ic('chevron-down',14),label,pill(n),right)
def containers_table(sel=(0,1,4), hov=None):
    rows=[grp('proxyman',4,ic('layers',13)+'<span class="el">Compose project · C:\\Users\\Andreas\\workspace\\proxyman\\compose.yaml</span>'+chip('In job Proxyman stack · daily 02:00','repeat'))]
    data=[('proxyman-dev-1','4c1f09a2b7d3','proxyman-dev:latest',st('run','Running · 2 h'),'8080, 8443','2 · 1.1 GB','Today 02:00',True),
          ('proxyman-haproxy-1','9be2710c44aa','haproxy:3.0',st('run','Running · 2 h'),'80, 443','1 · 212 KB','Today 02:00',True),
          ('proxyman-pebble-1','d07a35f1e6b2','ghcr.io/letsencrypt/pebble:latest',st('run','Running · 2 h'),'14000, 15000','—','Today 02:00',True),
          ('proxyman-challtestsrv-1','71c0ffab2e19','ghcr.io/letsencrypt/pebble-challtestsrv:latest',st('run','Running · 2 h'),'8055','—','Today 02:00',True),
          None,
          ('pg-scratch','a8e4410d93c5','postgres:17-alpine',st('run','Running · 3 d'),'5432','1 · 186 MB','Never',True),
          ('node-build','02bd6c7f81e0','node:24-trixie-slim',st('exit','Exited (0) · 6 h'),'—','2 · 412 MB','Never',False)]
    i=0
    for d in data:
        if d is None:
            rows.append(grp('Not in a Compose project',2)); continue
        rows.append(crow(i in sel,*d,cls='hov' if i==hov else '')); i+=1
    head=[chk('mix' if sel else False),th('Name',sort=True),th('Image'),th('State'),th('Ports'),th('Volumes'),th('Last backed up'),th('Actions',right=True)]
    return table(CCOLS,head,rows,'flex:none')
def containers_list():
    hdr=('<span class="h2">Containers</span>%s<span class="small t3">5 running · context desktop-linux</span><span class="sp"></span>%s%s'
         %(pill(6),combo('Group: Compose project'),btn('Back up containers…','archive','pri')))
    bulk=('<div class="bulk">%s<b class="strong">3 selected</b><span class="small t2">3 running · 4 volumes, 1.3 GB</span><span class="vsep"></span>%s%s%s<span class="vsep"></span>%s<span class="sp"></span>%s</div>'
          %(chk('mix'),btn('Start','play','sm dis'),btn('Stop','square','sm'),btn('Restart','rotate-cw','sm'),btn('Back up 3…','archive','sm pri'),btn('Clear','x','sm ghost',kbd='Esc')))
    foot='<div class="row small t3" style="margin-top:10px;flex:none">6 containers · refreshed 2 s ago<span class="sp"></span>Space selects · Shift+click selects a range · Enter opens · B backs up the selection</div>'
    idle=('<div class="sub" style="margin:30px 0 8px;color:var(--t3)">The same toolbar row with nothing selected: the filters sit where the selection bar is, so the table never moves</div>'
          '<div class="row" style="flex:none;gap:6px;height:34px">%s%s%s%s</div>')%(flt('All',6,True),flt('Running',5,dot='ok'),flt('Stopped',1),flt('Never backed up',2,dot='warn'))
    def mi(icon,label,k='',cls='',st=''):
        return '<div class="mi %s"%s>%s%s%s</div>'%(cls,(' style="%s"'%st) if st else '',ic(icon,15),label,('<kbd>%s</kbd>'%k) if k else '')
    menu=('<div class="menu" style="left:948px;top:440px;width:268px"><div class="mh2">node-build · exited</div>%s%s%s%s<div class="msep"></div>%s%s<div class="msep"></div>%s%s<div class="msep"></div>%s</div>')%(
        mi('arrow-right','Open','Enter'),mi('play','Start','S','hov'),mi('scroll-text','Logs','L'),mi('square-terminal','Open terminal','Ctrl+T',st='color:var(--t-dis)'),
        mi('archive','Back up…','B'),mi('archive-restore','Restore from a snapshot…',st='color:var(--t-dis)'),
        mi('copy','Copy name'),mi('copy','Copy ID  02bd6c7f81e0'),mi('trash-2','Remove container…','Del',st='color:var(--bad-t)'))
    return window(panel(hdr,bulk+'<div style="height:10px;flex:none"></div>'+containers_table()+foot+idle),'containers','Search containers',overlay=menu)

# ---------------------------------------------------------------- 3 container detail
def dock(tabs, sel, pane_title, term, h=222):
    t=''.join('<span class="tab%s">%s%s<span class="x">%s</span></span>'%(' sel' if i==sel else '',ic(icn,13),lab,ic('x',12)) for i,(icn,lab) in enumerate(tabs))
    bar='<div class="dockbar">%s%s<span class="sp"></span>%s%s%s</div>'%(t,ib('plus','sm',14),ib('columns-2','sm',14),ib('rows-2','sm',14),ib('chevron-down','sm',14))
    return '<div class="grip"><i></i></div><div class="dock" style="height:%dpx">%s<div class="tpanes"><div class="pane focus"><div class="pane-h"><span>%s</span><span class="x">%s</span></div><div class="term">%s</div></div></div></div>'%(h,bar,pane_title,ic('x',12),term)
def container_detail():
    hdr=('%s%s<span class="sp"></span>%s%s%s%s%s'%(crumb(['Containers','proxyman-dev-1']),bdg('ok','Running · 2 h','circle-play'),
         btn('Stop','square'),btn('Restart','rotate-cw'),btn('Open terminal','square-terminal','',kbd='Ctrl+T'),btn('Back up…','archive','pri'),ib('ellipsis')))
    tabs=dtabs(['Overview',('Mounts & volumes',4),('Environment',6),'Logs',('Backups',14)],'Overview')
    details=('<div class="card" style="padding:12px 16px"><div class="h3" style="margin-bottom:8px">Details</div>%s</div>')%kv([
        ('Image','<span class="mono small">proxyman-dev:latest</span> <span class="small t3">· built on this PC · 127.3 MB</span>'),
        ('ID','<span class="mono small">4c1f09a2b7d3</span> <span style="display:inline-block;vertical-align:-2px;color:var(--t3)">%s</span>'%ic('copy',13)),
        ('Created','9 Dec 21:14 <span class="t3">· started today 02:01</span>'),
        ('Command','<span class="mono small">proxyman serve --config /etc/proxyman/proxyman.toml</span>'),
        ('Ports','<span class="mono small">8080 → 8080/tcp · 8443 → 8443/tcp</span>'),
        ('Network','<span class="mono small">proxyman_default</span> <span class="t3 small">· 172.20.0.2</span>'),
        ('Compose','<span class="link">proxyman</span> <span class="t3">· service</span> dev'),
        ('Restart','unless-stopped')],'84px 1fr','gap:5px 12px;font-size:13.5px')
    mcols='70px minmax(0,1fr) minmax(0,1.05fr) 60px 128px'
    def m(t,src,dst,sz,inb):
        return ([chip(t), '<span class="mono el">%s</span>'%src, '<span class="mono t2 el">%s</span>'%dst, '<span class="num t2">%s</span>'%sz, inb],'')
    mounts=table(mcols,[th('Type'),th('Source'),th('Mounted at'),th('Size',right=True),th('In backups')],[
        m('Volume','proxyman_data','/var/lib/proxyman','1.1 GB','<span class="small c-ok row" style="gap:6px">%s Included</span>'%ic('check',13)),
        m('Volume','proxyman_certs','/etc/proxyman/certs','84 KB','<span class="small c-ok row" style="gap:6px">%s Included</span>'%ic('check',13)),
        m('Folder','C:\\…\\workspace\\proxyman','/src','2.3 GB','<span class="small t2">By job <span class="link">Workspace</span></span>'),
        m('tmpfs','—','/tmp','—','<span class="small t3">Temporary, not kept</span>')],'margin-top:12px;flex:none')
    def sn(t,sz,note):
        return '<div class="row small" style="height:28px">%s<span style="width:104px;flex:none">%s</span><span class="mono t2" style="width:64px;flex:none;text-align:right">%s</span><span class="t3 el" style="margin-left:8px">%s</span></div>'%(ic('circle-check',14,'c-ok'),t,sz,note)
    backups=('<div class="card" style="padding:12px 16px"><div class="row"><span class="h3">Backups</span>%s<span class="sp"></span><span class="small link">All 14 snapshots</span></div>'
             '<div class="small t2" style="margin:4px 0 8px">In the job <span class="link">Proxyman stack</span> · daily at 02:00 · next run tomorrow 02:00 · stopped for the copy</div>'
             '%s%s%s%s<div class="row" style="margin-top:10px">%s%s</div></div>')%(bdg('ok','Protected'),
             sn('Today 02:00','1.2 GB','config · image · 2 volumes'),sn('Yesterday 02:00','1.2 GB','config · image · 2 volumes'),sn('8 Dec 02:00','1.1 GB','config · image · 2 volumes'),sn('7 Dec 02:00','1.1 GB','config · 2 volumes — image unchanged'),
             btn('Restore…','archive-restore','sm'),btn('Back up now','play','sm ghost'))
    def e(k,v,secret=False):
        val=('<span class="mono t3">••••••••••••••••</span><span style="color:var(--t3)">%s</span>'%ic('eye',13)) if secret else '<span class="mono t2 el">%s</span>'%v
        return '<div class="row small" style="height:26px;gap:10px"><span class="mono" style="width:196px;flex:none">%s</span>%s</div>'%(k,val)
    env=('<div class="card" style="padding:12px 16px;margin-top:12px"><div class="row"><span class="h3">Environment</span><span class="sp"></span><span class="small link">All 6</span></div><div style="margin-top:6px">%s%s%s%s</div>'
         '<div class="small t3 row" style="gap:7px;margin-top:8px;align-items:flex-start">%s<span>2 values look like secrets and stay hidden. Backups keep them encrypted; showing one needs the vault unlocked.</span></div></div>')%(
         e('PROXYMAN_ENV','dev'),e('ACME_DIRECTORY','https://pebble:14000/dir'),e('PROXYMAN_ADMIN_TOKEN','',True),e('DATABASE_URL','',True),ic('lock',13,style='margin-top:2px'))
    body='<div class="row" style="gap:12px;align-items:flex-start;flex:1;min-height:0"><div style="flex:1.15;min-width:0">%s%s</div><div style="flex:1;min-width:0">%s%s</div></div>'%(details,mounts,backups,env)
    term=('<span class="d">Connected to proxyman-dev-1 (4c1f09a2b7d3) on context desktop-linux. Ctrl+D leaves the shell; the container keeps running.</span>\n'
          '/ # ps\nPID   USER       TIME  COMMAND\n    1 proxyman   0:03 proxyman serve --config /etc/proxyman/proxyman.toml\n   41 root       0:00 sh\n'
          '/ # ls /var/lib/proxyman\n<span class="b">hosts.d</span>      proxyman.db  state.json\n/ # <i class="cur"></i>')
    d=dock([('container','proxyman-dev-1'),('terminal','PowerShell 7')],0,'docker --context desktop-linux exec -it proxyman-dev-1 sh',term)
    return window(panel(hdr,tabs+body,pc_style='padding-top:0')+d,'containers','Search containers',term=True)

# ---------------------------------------------------------------- 4 compose
def compose():
    hdr=('%s%s<span class="sp"></span>%s%s%s%s%s'%(crumb(['Compose','proxyman']),bdg('ok','4 of 4 running','circle-play'),
         btn('Stop','square'),btn('Restart','rotate-cw'),btn('Down…','circle-stop'),btn('Back up project…','archive','pri'),ib('ellipsis')))
    strip=('<div class="row" style="padding:10px 14px;border:1px solid var(--b-subtle);border-radius:10px;background:var(--surface);gap:12px;flex:none">%s<div style="min-width:0"><div><b class="strong">Backed up as one unit</b> by the job <span class="link">Proxyman stack</span> · daily at 02:00</div>'
           '<div class="small t2">Last run today 02:00 — compose files, 4 container configurations, 1 image in full, 3 by reference, 3 volumes · 1.2 GB · 14 snapshots</div></div><span class="sp"></span>%s</div>')%(ic('shield-check',22,style='color:var(--ok)'),btn('Restore project…','archive-restore','sm'))
    scols='104px minmax(0,1.2fr) minmax(0,1.7fr) 124px 116px minmax(0,1.1fr) 88px'
    def s(svc,ctr,img,ports,vols):
        return (['<b class="strong">%s</b>'%svc,'<span class="link el">%s</span>'%ctr,'<span class="mono t2 el">%s</span>'%img,st('run','Running · 2 h'),'<span class="mono t2">%s</span>'%ports,'<span class="mono t2 el">%s</span>'%vols,
                 '<span class="ras">%s%s%s</span>'%(ra('square','Stop'),ra('scroll-text','Logs'),ra('square-terminal','Open terminal'))],'')
    svcs=table(scols,[th('Service'),th('Container'),th('Image'),th('State'),th('Ports'),th('Volumes'),th('Actions',right=True)],[
        s('dev','proxyman-dev-1','proxyman-dev:latest','8080, 8443','proxyman_data, proxyman_certs'),
        s('haproxy','proxyman-haproxy-1','haproxy:3.0','80, 443','proxyman_haproxy-run'),
        s('pebble','proxyman-pebble-1','ghcr.io/letsencrypt/pebble:latest','14000, 15000','—'),
        s('challtestsrv','proxyman-challtestsrv-1','ghcr.io/letsencrypt/pebble-challtestsrv:latest','8055','—')],'flex:none')
    def f(icon,name,sz,note,cls=''):
        return '<div class="row" style="height:34px;gap:10px;padding:0 12px;border-top:1px solid var(--b-subtle)">%s<span class="mono %s" style="font-size:13px">%s</span><span class="sp"></span><span class="small t3 el">%s</span><span class="mono small t2" style="width:52px;text-align:right;flex:none">%s</span></div>'%(ic(icon,15,style='color:var(--t2)'),cls,name,note,sz)
    files=('<div style="width:420px;flex:none"><div class="tbl"><div class="row" style="height:34px;padding:0 12px;gap:8px"><span class="h3">Compose files</span><span class="sp"></span><span class="small t3">all four go into every backup</span></div>%s%s%s%s</div>'
           '<div class="small t3 row" style="gap:7px;margin-top:8px;align-items:flex-start">%s<span>The build folder <span class="mono">.\\</span> (2.3 GB of source) is not copied here; the job <span class="link">Workspace</span> already covers it.</span></div></div>')%(
           f('file-code','compose.yaml','1.8 KB','changed 8 Dec'),f('file-code','compose.override.yaml','412 B','changed 21 Nov'),
           f('file-key','.env','96 B','3 values · kept encrypted'),f('file-text','Dockerfile','1.1 KB','builds service dev'),ic('info',13,style='margin-top:2px'))
    code=('<div class="code" style="flex:1;min-width:0;height:226px"><u># compose.yaml — read-only preview</u>\n<b>services:</b>\n  <b>dev:</b>\n    build: .\n    image: proxyman-dev:latest\n    ports: ["8080:8080", "8443:8443"]\n    env_file: .env\n    volumes:\n      - proxyman_data:/var/lib/proxyman\n      - proxyman_certs:/etc/proxyman/certs\n      - .:/src</div>')
    other=('<div class="ch off" style="width:264px;flex:none;padding:12px 14px"><div class="row">%s<b style="font-weight:500">Add a project folder…</b></div>'
           '<p>proxyman is the only project found. Projects are found from their containers; one that is fully down has none to find, so point superbackup at its folder to keep it listed and backed up.</p></div>')%ic('folder-plus',16,style='color:var(--t2)')
    body='%s%s%s<div style="height:18px;flex:none"></div><div class="row" style="gap:12px;align-items:flex-start;flex:none">%s%s%s</div>'%(
        strip,sech('Services',4,btn('Open terminal in project folder','square-terminal','ghost sm')),svcs,files,code,other)
    return window(panel(hdr,body),'compose','Search Compose projects')

# ---------------------------------------------------------------- 5 images
def images():
    cols='20px minmax(0,1fr) 116px 164px 108px 78px 146px 100px 60px'
    def r(repo,tg,used,iid,size,mode,last,built=False,cls='',inuse=True):
        u=('<span class="row small" style="gap:6px;min-width:0">%s<span class="link el">%s</span></span>'%(ic('container',13,style='color:var(--ok)'),used)) if inuse else '<span class="row small t3" style="gap:6px">%s not in use</span>'%ic('circle-dashed',13)
        md='<span class="combo" style="height:24px;font-size:12px;padding:0 6px 0 8px;gap:6px;width:136px">%s%s</span>'%(mode,ic('chevron-down',13))
        nm='<span class="nm"><span class="icb">%s</span><b class="link">%s</b>%s</span>'%(ic('disc-3',14),repo,('<span class="bdg neu" style="height:18px;font-size:11px;padding:0 6px">Built here</span>' if built else ''))
        lc=('<span class="small t2">%s</span>'%last) if last else '<span class="small t3">—</span>'
        return ([chk(False),nm,tag(tg),u,'<span class="mono t3" title="Click to copy">%s</span>'%iid,'<span class="num">%s</span>'%size,md,lc,
                 '<span class="ras">%s%s</span>'%(ra('download','Pull again','off' if built else ''),ra('trash-2','Remove…','off' if inuse else 'd'))],cls)
    rows=[r('mcr.microsoft.com/playwright','v1.65.2-noble','','e2cad1601112','993.1 MB','Reference only','',inuse=False),
          r('proxyman-toolbox','24','','adbca09bef12','235.9 MB','Full copy','',built=True,inuse=False,cls='hov'),
          r('proxyman-dev','latest','proxyman-dev-1','236f4daf67fb','127.3 MB','Full copy','Today 02:00',built=True),
          r('postgres','17-alpine','pg-scratch','5b1c8e44a0d7','96.4 MB','Reference only',''),
          r('node','24-trixie-slim','node-build','9f50a25ba492','85.9 MB','Reference only',''),
          r('haproxy','3.0','proxyman-haproxy-1','483f62025c61','41.1 MB','Reference only','Today 02:00'),
          r('debian','trixie-slim','','cf7c9dcedc05','29.8 MB','Reference only','',inuse=False),
          r('alpine','latest','','444018b91268','3.9 MB','Reference only','',inuse=False),
          r('ghcr.io/letsencrypt/pebble','latest','proxyman-pebble-1','8e3911ad8bb6','3.8 MB','Reference only','Today 02:00'),
          r('ghcr.io/…/pebble-challtestsrv','latest','proxyman-challtestsrv-1','776950312230','3.3 MB','Reference only','Today 02:00')]
    tb=table(cols,[chk(False),th('Repository'),th('Tag'),th('Used by'),th('ID'),th('Size',sort=True,right=True),th('In a backup, keep'),th('Last backed up'),th('Actions',right=True)],rows,'flex:none')
    hdr=('<span class="h2">Images</span><span class="small t3 mono">1.6 GB</span><span class="sp"></span>%s%s%s<span class="vsep"></span>%s'
         %(flt('All',10,True),flt('In use',6,dot='ok'),flt('Unused',4),btn('Remove unused…','trash-2','dghost')))
    def ex(icon,title,body,foot):
        return '<div class="ch" style="flex:1"><div class="row">%s<b>%s</b></div><p>%s</p><div class="need">%s<span>%s</span></div></div>'%(ic(icon,16,style='color:var(--accent)'),title,body,ic('info',13,style='margin-top:1px'),foot)
    expl='<div class="row" style="gap:12px;align-items:stretch;margin-top:14px;flex:none">%s%s%s</div>'%(
        ex('link','Reference only','The backup remembers the repository, tag and exact digest. On restore the image is pulled again from its registry.','A few hundred bytes. Needs the registry to be reachable and to still hold that digest when you restore.'),
        ex('disc-3','Full copy','Every layer of the image is stored in the backup, so a restore needs no registry and no network beyond your destination.','The image’s size, once; layers that have not changed are not stored twice.'),
        ex('hammer','Built here','An image built on this PC has no registry to come back from, so it is always kept in full when a job includes its container.','proxyman-toolbox is used by nothing and is in no job: today it exists only on this PC.'))
    return window(panel(hdr,tb+expl),'images','Search images')

# ---------------------------------------------------------------- 6 volumes
def volumes():
    cols='20px minmax(0,1fr) 150px 68px 104px 88px'
    def r(name,used,size,last,sel=False,anon=False,inuse=True,cls=''):
        nm='<span class="nm">%s<b class="%s el">%s</b>%s</span>'%(ic('database',15,style='color:var(--t2)'),'mono' if anon else 'link',name,'<span class="small t3">anonymous</span>' if anon else '')
        u=('<span class="small link el">%s</span>'%used) if inuse else '<span class="small t3">not in use</span>'
        lc=('<span class="small t2">%s</span>'%last) if last!='Never' else '<span class="small c-warn">Never</span>'
        return ([chk(sel),nm,u,'<span class="num">%s</span>'%size,lc,'<span class="ras">%s%s%s</span>'%(ra('folder-open','Browse the latest snapshot','' if last!='Never' else 'off'),ra('archive','Back up…','acc'),ra('archive-restore','Restore…','' if last!='Never' else 'off'))],('sel ' if sel else '')+cls)
    rows=[r('proxyman_data','proxyman-dev-1','1.1 GB','Today 02:00',sel=True),
          r('buildx_buildkit_default_state','','941 MB','Never',inuse=False),
          r('playwright-browsers','','688 MB','Never',inuse=False),
          r('node-build_cache','node-build','412 MB','Never'),
          r('pg-scratch_data','pg-scratch','186 MB','Never',cls='hov'),
          r('toolbox_home','','38 MB','2 Dec 02:00',inuse=False),
          r('proxyman_haproxy-run','proxyman-haproxy-1','212 KB','Today 02:00'),
          r('proxyman_certs','proxyman-dev-1','84 KB','Today 02:00'),
          r('8f3a1c07d2…5be9b0d2','node-build','12 KB','Never',anon=True),
          r('c41be0d96a…0377a2f1','','0 B','Never',anon=True,inuse=False)]
    tb=table(cols,[chk('mix'),th('Name'),th('Used by'),th('Size',sort=True,right=True),th('Last backed up'),th('Actions',right=True)],rows,'flex:1;min-width:0;align-self:flex-start')
    def sn(t,sz,note):
        return '<div class="row small" style="height:28px">%s<span style="width:104px;flex:none">%s</span><span class="mono t2" style="width:60px;flex:none;text-align:right">%s</span><span class="t3 el" style="margin-left:8px">%s</span></div>'%(ic('circle-check',14,'c-ok'),t,sz,note)
    pane=('<div style="width:388px;flex:none;border:1px solid var(--b-subtle);background:var(--surface);border-radius:10px;padding:16px;display:flex;flex-direction:column;gap:12px;align-self:stretch">'
          '<div class="row">%s<span class="h2">proxyman_data</span>%s<span class="sp"></span>%s</div>'
          '<div class="row">%s%s%s</div><div class="hr"></div>%s<div class="hr"></div>'
          '<div class="row"><span class="h3">Snapshots</span>%s<span class="sp"></span><span class="small link">Open in Snapshots</span></div><div>%s%s%s%s%s</div>'
          '<div class="small t3 row" style="gap:7px;align-items:flex-start">%s<span>Restore puts a snapshot into a new volume, into this one, or into a folder on this PC. Replacing this volume stops proxyman-dev-1 first and asks you to confirm.</span></div>'
          '<span class="sp"></span><div class="row"><span class="small t3">Enter opens the volume page</span><span class="sp"></span>%s</div></div>')%(
          ic('database',18,style='color:var(--accent)'),bdg('ok','Protected'),ib('x','sm'),
          btn('Back up now','play','sm'),btn('Restore…','archive-restore','sm'),btn('Browse files','folder-open','sm ghost'),
          kv([('Size','<span class="mono small">1.1 GB</span> <span class="t3 small">· 18,412 files</span>'),('Used by','<span class="link">proxyman-dev-1</span> <span class="t3 small">at</span> <span class="mono small">/var/lib/proxyman</span>'),
              ('Driver','local <span class="t3 small">· created 21 Nov</span>'),('In job','<span class="link">Proxyman stack</span> <span class="t3 small">· daily at 02:00</span>'),
              ('Copied','while proxyman-dev-1 is stopped <span class="t3 small">(job setting)</span>')],'76px 1fr','gap:7px 12px'),
          pill(14),
          sn('Today 02:00','1.1 GB','212 files changed · 41 MB new'),sn('Yesterday 02:00','1.1 GB','96 files changed · 18 MB new'),sn('8 Dec 02:00','1.0 GB','1,204 files changed'),sn('7 Dec 02:00','1.0 GB','no changes'),sn('6 Dec 02:00','1.0 GB','33 files changed'),
          ic('info',13,style='margin-top:2px'),btn('Open volume','arrow-right','ghost sm'))
    hdr=('<span class="h2">Volumes</span><span class="small t3 mono">3.4 GB</span><span class="sp"></span>%s%s%s%s<span class="vsep"></span>%s'
         %(flt('All',10,True),flt('In use',6,dot='ok'),flt('Unused',4),flt('Never backed up',6,dot='warn'),btn('Back up volumes…','archive','pri')))
    return window(panel(hdr,'<div class="row" style="gap:12px;align-items:stretch;flex:1;min-height:0">%s%s</div>'%(tb,pane)),'volumes','Search volumes')

FRAMES=[
 (1,'New sidebar and top bar — Dashboard',
  'One sidebar for the whole app, grouped the way a container manager groups its lists: small-caps <b>group headers</b>, a <b>count</b> on every list, a chevron to fold a group. BACKUP holds what superbackup has always done; CONTAINERS and WSL are new and end in their own <b>Snapshots</b>; DEVELOPER keeps Git and Credentials. Storage providers moved inside Destinations and About inside Settings. The <b>engine card</b> at the bottom left says which Docker context is in use and whether Docker and WSL are up; clicking it switches context. Top bar: sidebar toggle, back and forward, one search field (filters this list as you type, <b>Ctrl+K</b> searches everything and runs commands), terminal toggle, vault state. The dashboard gains one row — <b>Protected on this PC</b> — that says how much of each kind is in a job.',
  dashboard),
 (2,'Containers — three selected, selection bar',
  'Every container on the current engine, grouped by Compose project. Columns stop at what a backup decision needs: image, state, published ports, volumes with their size, and <b>when it was last backed up</b> (amber “Never” is the thing to act on). Each row has five icon buttons — stop or start, restart, logs, open terminal, back up. Ticking rows swaps the filter pills for a <b>selection bar</b> in the same 34px slot: Start is disabled because all three are already running; <b>Back up 3…</b> is the one filled button. The strip under the table shows the same slot with nothing selected.',
  containers_list),
 (3,'Container detail — Overview, with the terminal hand-off',
  'Opening a container gives five tabs: Overview, Mounts &amp; volumes, Environment, Logs, Backups. Overview answers “what is this and is it safe”: where each mount comes from and <b>whether it is in a backup</b> (the bind-mounted source folder is covered by the Workspace job and says so, rather than being copied twice), the last snapshots, and the environment with <b>secret-looking values masked</b>. “Open terminal” does not open a window of its own: it adds a tab to the existing terminal dock running <span class="mono">docker exec -it … sh</span>, named after the container.',
  container_detail),
 (4,'Compose — one project, services and its files',
  'A Compose project is the natural unit to back up: its files, every service’s container configuration, the images and the named volumes, restored together. The strip at the top says which job does that. Services reuse the container row actions. <b>Compose files</b> lists exactly what goes into the backup — including <span class="mono">.env</span>, flagged as holding secrets and kept encrypted — and says why the build folder is left to the Workspace job. Stop, Restart and Down act on the whole project; Down asks first. The dashed card covers the one thing Docker cannot tell us: a project that is fully down.',
  compose),
 (5,'Images — what a backup keeps of each one',
  'The list a container manager shows, minus building and registry sign-in, plus the one decision a backup needs: <b>Reference only</b> (remember repository, tag and digest; pull again on restore) or <b>Full copy</b> (store the layers). The choice is per image and is used by every job that includes a container made from it. Images <b>built on this PC</b> are marked and default to Full copy, because nothing can pull them back. Remove is offered only for images nothing uses. The three cards under the table are the permanent explanation of the column.',
  images),
 (6,'Volumes — list and details pane',
  'Volumes are where the irreplaceable data is, so this is the list most worth reading: size (sorted largest first), who uses it, and when it was last backed up. Selecting a row opens the same right-hand <b>details pane</b> the Jobs screen uses — its job, how it is copied, its snapshots, and Back up now / Restore / Browse files. Anonymous volumes show a shortened id and the word “anonymous”; long names elide in the middle. Rows that have never been backed up cannot be browsed or restored, so those two buttons are dimmed rather than hidden.',
  volumes),
]
