from sb import *
import f_a

def field(label, value, help='', mono=True, w='', right=''):
    return ('<div><div class="lbl" style="font-weight:500;font-size:13px;margin-bottom:4px">%s</div><div class="row"><div class="inp" style="flex:1;%s"><span class="%s el" style="font-size:13px">%s</span></div>%s</div>%s</div>'
            %(label,w,'mono' if mono else '',value,right,('<div class="help">%s</div>'%help) if help else ''))
def optcard(title, body, sel=False, cls='', inner='', badge=''):
    return ('<div class="opt %s %s" style="flex-direction:column;gap:0"><div class="row" style="align-items:flex-start;gap:10px">%s<div style="flex:1;min-width:0"><b>%s%s</b><small>%s</small></div></div>%s</div>'
            %('sel' if sel else '',cls,'<i class="rad%s" style="margin-top:2px"></i>'%(' on' if sel else ''),title,(' '+badge) if badge else '',body,inner))

# ---------------------------------------------------------------- 7 back up containers sheet
def backup_sheet():
    def ir(c,label,note='',sz='',sub=False,dim=False,extra=''):
        return '<div class="ir%s"%s>%s<span class="el">%s%s</span>%s<span class="sz">%s</span></div>'%(' s2' if sub else '',' style="color:var(--t2)"' if dim else '',c,label,(' <span class="small t3">%s</span>'%note) if note else '',extra,sz)
    seg='<span class="seg" style="height:24px;margin-left:8px;flex:none"><span class="sel" style="padding:0 9px">Full copy</span><span style="padding:0 10px">Reference only</span></span>'
    dev=('<div class="inc"><div class="ih">%s%s<b class="strong">proxyman-dev-1</b><span class="small t3 el">proxyman-dev:latest · running</span><span class="sp"></span>%s<span class="mono small" style="margin-left:8px">1.2 GB</span></div>%s%s%s%s%s%s%s</div>')%(
        ic('chevron-down',14,style='color:var(--t3)'),ic('container',16,style='color:var(--t2)'),chip('also in Proxyman stack','repeat'),
        ir(chk(True,'lock'),'Configuration','how to recreate it: ports, environment, mounts, labels — always','12 KB'),
        ir(chk(True),'Image','built here, cannot be pulled again','127.3 MB',extra=seg),
        ir(chk(True),'Named volumes','',  '1.1 GB',extra='<span class="combo" style="height:24px;font-size:12px;margin-left:8px;padding:0 6px 0 8px;gap:6px;flex:none">All 2 %s</span>'%ic('chevron-down',13)),
        ir(chk(True),'<span class="mono" style="font-size:12px">proxyman_data</span>','at /var/lib/proxyman','1.1 GB',sub=True),
        ir(chk(True),'<span class="mono" style="font-size:12px">proxyman_certs</span>','at /etc/proxyman/certs','84 KB',sub=True),
        ir(chk(False),'Host folder <span class="mono" style="font-size:12px">C:\\…\\workspace\\proxyman</span>','already in the job Workspace','2.3 GB',dim=True),
        ir(chk(True),'Compose files','compose.yaml, compose.override.yaml, .env, Dockerfile','3.4 KB'))
    def closed(name,img,summary,sz,badge=''):
        return ('<div class="inc"><div class="ih">%s%s<b class="strong">%s</b><span class="small t3" style="flex:none">%s</span>%s<span class="sp"></span><span class="small t2 el">%s</span><span class="mono small" style="margin-left:10px;flex:none">%s</span></div></div>')%(
            ic('chevron-right',14,style='color:var(--t3)'),ic('container',16,style='color:var(--t2)'),name,img,badge,summary,sz)
    left=('<div style="width:596px;flex:none;display:flex;flex-direction:column"><div class="sect">What to include</div>%s%s%s'
          '<div class="small t3 row" style="gap:7px;margin-top:10px;align-items:flex-start">%s<span>Untick <b class="strong" style="color:var(--t2)">Named volumes</b> to back up only how a container is made. It can then be recreated, with empty volumes. Host folders are left to an ordinary folder job so they are not stored twice.</span></div></div>')%(
          dev,closed('proxyman-haproxy-1','haproxy:3.0','Configuration · image reference · 1 volume','212 KB','<span title="Also in the job Proxyman stack" style="color:var(--t3)">%s</span>'%ic('repeat',13)),
          closed('pg-scratch','postgres:17-alpine','Configuration · image reference · 1 volume','186 MB','<span class="bdg warn" style="height:18px;font-size:11px;padding:0 6px">Database</span>'),
          ic('info',13,style='margin-top:2px'))
    right=('<div style="flex:1;min-width:0;display:flex;flex-direction:column;gap:8px"><div class="sect" style="margin:0">While a container’s volumes are copied</div>%s%s%s%s'
           '<div class="row" style="margin-top:2px;align-items:flex-start">%s<div><div>Start them again afterwards</div><div class="small t3">Only those that were running. If one does not stop within 30 s it is left alone and the run says so.</div></div></div></div>')%(
           optcard('Stop the container','It is stopped, its volumes are copied, and it is started again. Nothing can change during the copy. About 40 s of downtime for proxyman-dev-1; a few seconds for the others.',True,badge='<span class="bdg ok" style="height:18px;font-size:11px;padding:0 6px;vertical-align:1px">Safest</span>'),
           optcard('Pause the container','Its programs are frozen in place and continue afterwards. No restart, but anything a program still holds in memory is not in the copy.'),
           optcard('Copy while it runs','No interruption. <span style="color:var(--warn-t)">Files that change during the copy can be saved half-written. Do not use this for databases.</span>',cls='warnb',badge='<span class="bdg warn" style="height:18px;font-size:11px;padding:0 6px;vertical-align:1px">%sMay be inconsistent</span>'%ic('triangle-alert',12)),
           banner('info','<b class="strong">pg-scratch runs PostgreSQL.</b> A database copied while it runs may not open again, so it is always stopped for its copy, whichever choice is made above. <span class="link" style="color:inherit;text-decoration:underline">Change for this container…</span>','database'),chk(True))
    body='<div class="row" style="gap:20px;align-items:flex-start">%s%s</div>'%(left,right)
    foot=('<span class="small t2">3 containers · 1 image in full, 2 by reference · 4 volumes · about <b class="strong mono">1.4 GB</b> before deduplication</span><span class="sp"></span>%s%s'
          %(btn('Cancel'),btn('Continue — where and when','arrow-right','pri foc')))
    steps='<span class="stepsnav"><b><span class="nn">1</span>What to include</b>%s<span class="row" style="gap:7px"><span class="nn">2</span>Where and when</span></span>'%ic('chevron-right',13)
    m=modal('Back up 3 containers',body,foot,1016,212,66,icon='archive',sub='on Docker context desktop-linux · the result is an ordinary job with the source type Containers')
    m=m.replace('<span class="sp"></span><span class="ib "',steps+'<span class="sp"></span><span class="ib "',1).replace('<div><div class="h2">Back up 3 containers</div>','<div style="margin-right:24px"><div class="h2">Back up 3 containers</div>',1)
    hdr=('<span class="h2">Containers</span>%s<span class="small t3">5 running · context desktop-linux</span><span class="sp"></span>%s%s'%(pill(6),combo('Group: Compose project'),btn('Back up containers…','archive','pri')))
    under=panel(hdr,'<div class="bulk"><b class="strong">3 selected</b></div><div style="height:10px;flex:none"></div>'+f_a.containers_table())
    return window(under,'containers','Search containers',overlay=m)

# ---------------------------------------------------------------- 8 jobs, containers job running
def jobs_running():
    cols='20px minmax(0,1fr) minmax(0,1.45fr) 48px minmax(0,1.1fr) 100px 52px'
    od=ic('cloud',15,style='color:var(--t2)'); sj=ic('database',15,style='color:var(--t2)')
    def r(icon,name,src,dests,sched,last,act,cls='',actcls='t2'):
        return ([ic(icon,16,style='color:var(--t2)'),'<div class="el"><span class="strong">%s</span></div>'%name,'<span class="t2 el">%s</span>'%src,'<span class="row" style="gap:6px">%s</span>'%dests,
                 '<span class="t2 el">%s</span>'%sched,'<span class="t2 small">%s</span>'%last,'<span class="small %s" style="text-align:right">%s</span>'%(actcls,act)],cls)
    tb=table(cols,[th(''),th('Name',sort=True),th('Backs up'),th('To'),th('Schedule'),th('Last run'),th('')],[
        r('folder','Workspace','Folders <span class="t3">· 1 folder</span>',od+sj,'Daily at 00:30','Today 00:34','Run now'),
        r('container','Proxyman stack','Containers <span class="t3">· proxyman</span>',od+sj,'Daily at 02:00','Running · 46%','Stop','sel','c-bad'),
        r('square-terminal','Ubuntu (WSL)','WSL <span class="t3">· Ubuntu</span>',sj,'Sundays at 03:00','Sun 03:41','Run now'),
        r('key-square','Keys','Folders <span class="t3">· 4 SSH keys</span>',od+sj,'Daily at 01:00','Today 01:00','Run now')],'flex:1;min-width:0;align-self:flex-start')
    def stp(icon,cls,title,sub='',sz='',dim=False):
        return '<div class="stp"%s>%s<div style="min-width:0"><div class="el">%s</div>%s</div><span class="sz">%s</span></div>'%(' style="color:var(--t2)"' if dim else '',ic(icon,15,cls),title,('<small>%s</small>'%sub) if sub else '',sz)
    def sub(icon,cls,label,r=''):
        return '<div class="row small" style="height:22px;gap:8px;padding-left:24px">%s<span class="%s">%s</span><span class="sp"></span><span class="mono t2">%s</span></div>'%(ic(icon,13,cls),'' if cls!='c-t3' else 't2',label,r)
    steps=('<div class="steps">%s%s%s%s%s%s%s%s%s%s%s%s</div>')%(
        stp('circle-check','c-ok','Compose files','','3.4 KB'),
        stp('circle-check','c-ok','proxyman-challtestsrv-1','','1 s'),
        stp('circle-check','c-ok','proxyman-pebble-1','','1 s'),
        stp('loader','c-info','<b class="strong">proxyman-dev-1</b>','Stopped at 02:00:41 for the copy','31 s'),
        sub('check','c-ok','Configuration','12 KB'),sub('check','c-ok','Image, full copy','127.3 MB'),sub('check','c-ok','Container stopped',''),
        sub('loader','c-info','Volume proxyman_data','612 MB of 1.1 GB'),sub('circle','c-t3','Volume proxyman_certs','84 KB'),sub('circle','c-t3','Start the container again',''),
        stp('circle','c-t3','proxyman-haproxy-1','Will be stopped for about 2 s','',True),
        stp('circle','c-t3','Finish and verify at OneDrive and StorJ','','',True))
    pane=('<div style="width:432px;flex:none;border:1px solid var(--b-subtle);background:var(--surface);border-radius:10px;padding:16px;display:flex;flex-direction:column;gap:11px;align-self:stretch">'
          '<div class="row">%s<span class="h2">Proxyman stack</span>%s<span class="sp"></span>%s</div>'
          '<div class="small t2" style="margin-top:-6px">Containers on desktop-linux · project proxyman · started 02:00 by schedule</div>'
          '<div><div class="bar h8"><i style="width:46%%"></i></div><div class="mono small t2" style="margin-top:6px">Container 3 of 4 · 740 MB of 1.2 GB · about 20 s left</div></div>'
          '<div class="row">%s%s%s</div>%s<div class="hr"></div><div class="row"><span class="h3">This run</span><span class="sp"></span><span class="small t3">one container at a time</span></div>%s'
          '<div class="hr"></div><div class="row small" style="gap:10px">%s<span style="width:64px">OneDrive</span><div class="bar" style="flex:1"><i style="width:38%%"></i></div><span class="mono t2" style="width:34px;text-align:right">38%%</span></div>'
          '<div class="row small" style="gap:10px;margin-top:-4px">%s<span style="width:64px">StorJ</span><div class="bar" style="flex:1"><i style="width:46%%"></i></div><span class="mono t2" style="width:34px;text-align:right">46%%</span></div>'
          '<span class="sp"></span><div class="row"><span class="small t3">Enter opens the full job page</span><span class="sp"></span>%s</div></div>')%(
          ic('container',18,style='color:var(--accent)'),bdg('info','Running'),ib('x','sm'),
          btn('Stop','square','sm'),btn('Edit','pencil','sm'),btn('Open run','arrow-right','sm ghost'),
          banner('warn','<b class="strong">proxyman-dev-1 is down for the copy.</b> Ports 8080 and 8443 do not answer until its volumes are copied — about 20 s. Stopping the run starts it again straight away.','circle-pause').replace('class="banner warn"','class="banner warn" style="font-size:12.5px;line-height:17px;padding:8px 12px"'),
          steps,ic('cloud',15,style='color:var(--t2)'),ic('database',15,style='color:var(--t2)'),btn('Open job','arrow-right','ghost sm'))
    hdr=('<span class="h2">Jobs</span>%s<span class="sp"></span>%s%s%s%s<span class="vsep"></span>%s'%(pill(4),flt('All',4,True),flt('Folders',2),flt('Containers',1),flt('WSL',1),btn('New job','plus','pri')))
    return window(panel(hdr,'<div class="row" style="gap:12px;align-items:stretch;flex:1;min-height:0">%s%s</div>'%(tb,pane)),'jobs','Search jobs',event='02:00 Proxyman stack started (schedule)')

# ---------------------------------------------------------------- restore layout shared by 9 and 12
def timeline(title, n, groups, dest):
    h='<div class="tbl" style="width:292px;flex:none;align-self:stretch;display:flex;flex-direction:column"><div class="row" style="height:42px;padding:0 12px;gap:8px;flex:none"><span class="h3">%s</span>%s<span class="sp"></span>%s</div><div class="hr"></div><div class="tl">'%(title,pill(n),dest)
    for day,items in groups:
        h+='<div class="day">%s</div>'%day
        for t,sz,note,sel in items:
            h+='<div class="sn%s">%s<span>%s</span><span class="small t3">%s</span><span class="sz">%s</span></div>'%(' sel' if sel else '',ic('circle-check',14,'c-ok'),t,note,sz)
    return h+'</div></div>'
def will(icon,cls,title,sub='',sz=''):
    return '<div class="stp">%s<div style="min-width:0"><div>%s</div>%s</div><span class="sz">%s</span></div>'%(ic(icon,15,cls),title,('<small>%s</small>'%sub) if sub else '',sz)
def restore_page(sel, crumbs, chipl, tl, opts, right, footnote, primary, search):
    hdr='%s%s<span class="sp"></span>%s'%(crumb(crumbs),chipl,combo('From: fastest destination'))
    mid='<div style="flex:1;min-width:0;display:flex;flex-direction:column;gap:8px"><div class="sect" style="margin:4px 0 0">What to restore</div>%s</div>'%opts
    rt='<div style="width:356px;flex:none;display:flex;flex-direction:column;gap:10px">%s</div>'%right
    foot=('<div class="row" style="flex:none;height:52px;margin:12px -20px -20px;padding:0 20px;border-top:1px solid var(--b-subtle);background:var(--surface)">%s<span class="small t2">%s</span><span class="sp"></span>%s%s</div>'
          %(ic('shield-check',16,style='color:var(--ok)'),footnote,btn('Cancel'),btn(primary,'archive-restore','pri foc')))
    return window(panel(hdr,'<div class="row" style="gap:16px;align-items:flex-start;flex:1;min-height:0">%s%s%s</div>%s'%(tl,mid,rt,foot)),sel,search)

# ---------------------------------------------------------------- 9 restore container
def restore_container():
    tl=timeline('Snapshots',14,[
        ('Today',[('02:00','1.2 GB','',True)]),
        ('Yesterday',[('02:00','1.2 GB','',False)]),
        ('This week',[('Tue 8 Dec 02:00','1.1 GB','',False),('Mon 7 Dec 02:00','1.1 GB','',False),('Sun 6 Dec 02:00','1.1 GB','',False),('Sat 5 Dec 02:00','1.1 GB','',False),('Fri 4 Dec 02:00','1.0 GB','',False)]),
        ('Older · one kept per week',[('Sun 29 Nov 02:00','1.0 GB','',False),('Sun 22 Nov 02:00','0.9 GB','',False)])],
        '<span class="small t3">OneDrive · StorJ</span>')
    inner=('<div style="margin:10px 0 2px 26px;padding:12px;border-radius:8px;background:var(--canvas);border:1px solid var(--b-subtle);display:flex;flex-direction:column;gap:10px">'
           '<div class="row" style="gap:12px;align-items:flex-start"><div style="flex:1;min-width:0">%s</div><div style="flex:1;min-width:0">%s</div></div>'
           '<div class="row">%s<span>Start it when the restore is done</span><span class="sp"></span><span class="small t3">off: its ports are in use</span></div></div>')%(
           field('Name','proxyman-dev-1-restored','The name is free on desktop-linux.'),field('New volumes get the suffix','-restored','2 new volumes; the originals are not touched.'),chk(False))
    opts=(optcard('As a new container','Creates a second container beside the one that exists, with its own copies of the volumes. Nothing that exists is changed.',True,inner=inner)+
          optcard('Replace proxyman-dev-1','Stops and removes the container that exists and overwrites its 2 volumes with this snapshot. <span style="color:var(--bad-t)">Everything written since today 02:00 is lost.</span> Asks you to type the container’s name.',cls='dangerb',badge='<span class="bdg bad" style="height:18px;font-size:11px;padding:0 6px;vertical-align:1px">Destructive</span>')+
          optcard('Volumes only','Puts proxyman_data and proxyman_certs back — into new volumes, or over the ones that exist. No container is created.')+
          optcard('Image only','Loads proxyman-dev:latest (127.3 MB) back into the engine. Useful when the image was removed or rebuilt.')+
          optcard('Extract files to a folder','Writes the volume contents, the configuration and the compose files to a folder on this PC. Needs no Docker engine.'))
    right=('<div class="card" style="padding:12px 16px"><div class="h3" style="margin-bottom:4px">What will be created</div><div class="steps">%s%s%s%s%s</div></div>'
           '<div class="card" style="padding:12px 16px"><div class="h3" style="margin-bottom:4px">Checked before anything is written</div><div class="steps">%s%s%s</div>'
           '<div style="margin:6px 0 0 24px;display:flex;flex-direction:column;gap:6px"><div class="row small">%s<span>Leave the restored container stopped</span></div><div class="row small">%s<span>Publish it on other ports: <span class="mono">18080, 18443</span></span></div></div></div>'
           '<div class="small t3 row" style="gap:7px;align-items:flex-start">%s<span>1.1 GB to download from OneDrive, about 2 minutes. Snapshot <span class="mono">k4e19c07ab52</span>, taken while the container was stopped.</span></div>')%(
           will('plus','c-ok','Container <span class="mono small">proxyman-dev-1-restored</span>','Same image, environment, mounts and restart policy'),
           will('plus','c-ok','Volume <span class="mono small">proxyman_data-restored</span>','','1.1 GB'),
           will('plus','c-ok','Volume <span class="mono small">proxyman_certs-restored</span>','','84 KB'),
           will('equal','c-t3','Image <span class="mono small">proxyman-dev:latest</span>','Already on desktop-linux with the same digest — not loaded again'),
           will('equal','c-t3','Network <span class="mono small">proxyman_default</span>','Exists — the new container joins it'),
           will('circle-check','c-ok','The name is free'),will('circle-check','c-ok','desktop-linux has room','1.1 GB needed · 212 GB free'),
           will('triangle-alert','c-warn','<b class="strong">Ports 8080 and 8443 are in use</b>','by proxyman-dev-1, which is running'),
           rad(True),rad(False),ic('info',13,style='margin-top:2px'))
    return restore_page('csnap',['Snapshots','proxyman-dev-1','Today 02:00'],chip('Container · job Proxyman stack','container'),tl,opts,right,
                        'This restore adds a container and two volumes. Nothing that exists on desktop-linux is changed.','Restore as a new container','Search snapshots')

# ---------------------------------------------------------------- 10 WSL distributions
def wsl_list(overlay='', sel_row=0):
    cols='20px minmax(0,1.2fr) 60px 108px 80px 104px 118px'
    def r(sel,name,ver,state,size,last,running,default=False):
        nm='<span class="nm">%s<b class="link">%s</b>%s</span>'%(ic('square-terminal',15,style='color:var(--t2)'),name,'<span class="bdg neu" style="height:18px;font-size:11px;padding:0 6px">%sDefault</span>'%ic('star',11) if default else '')
        lc=('<span class="small t2">%s</span>'%last) if last!='Never' else '<span class="small c-warn">Never</span>'
        acts='<span class="ras">%s%s%s%s</span>'%(ra('square','Stop') if running else ra('play','Start','go'),ra('square-terminal','Open terminal — wsl -d %s'%name),ra('archive','Back up…','acc'),ra('archive-restore','Restore…','' if last!='Never' else 'off'))
        return ([chk(sel),nm,'<span class="t2">WSL %s</span>'%ver,state,'<span class="num">%s</span>'%size,lc,acts],'sel' if sel else '')
    def util(name,owner,size):
        return ('<div class="tr dim" style="grid-template-columns:20px minmax(0,1fr) auto 86px">%s<span class="nm">%s<b style="font-weight:400">%s</b></span><span class="small t2">Managed by %s — its containers are backed up from Containers</span><span class="num">%s</span></div>'
                %(ic('lock',14,style='color:var(--t3)'),ic('square-terminal',15,style='color:var(--t3)'),name,owner,size))
    rows=[r(sel_row==0,'Ubuntu','2',st('run','Running'),'38.4 GB','Sun 03:00',True,True),
          r(sel_row==1,'proxyman-dev','2',st('stop','Stopped'),'6.2 GB','Never',False)]
    tb=table(cols,[chk('mix' if sel_row is not None else False),th('Name',sort=True),th('Version'),th('State'),th('On disk',right=True),th('Last backed up'),th('Actions',right=True)],rows,'flex:none')
    ut=('<div class="row" style="margin:22px 0 8px;gap:8px;flex:none"><span class="h3">Managed by other apps</span>%s<span class="small t3">not backed up, cannot be selected</span></div><div class="tbl" style="flex:none"><div style="margin-top:-1px">%s%s</div></div>'
        '<div class="small t3 row" style="gap:7px;margin-top:10px;align-items:flex-start;flex:none">%s<span>These hold a container engine’s own files and are rebuilt by reinstalling it. Show them as ordinary distributions in Settings → Containers &amp; WSL.</span></div>')%(
        pill(2),util('docker-desktop','Docker Desktop','4.1 GB'),util('rancher-desktop','Rancher Desktop','2.7 GB'),ic('info',13,style='margin-top:2px'))
    def sn(t,sz,note):
        return '<div class="row small" style="height:28px">%s<span style="width:104px;flex:none">%s</span><span class="mono t2" style="width:60px;flex:none;text-align:right">%s</span><span class="t3 el" style="margin-left:8px">%s</span></div>'%(ic('circle-check',14,'c-ok'),t,sz,note)
    pane=('<div style="width:388px;flex:none;border:1px solid var(--b-subtle);background:var(--surface);border-radius:10px;padding:16px;display:flex;flex-direction:column;gap:12px;align-self:stretch">'
          '<div class="row">%s<span class="h2">Ubuntu</span>%s<span class="sp"></span>%s</div>'
          '<div class="row" style="flex-wrap:wrap">%s%s%s%s</div><div class="hr"></div>%s<div class="hr"></div>'
          '<div class="row"><span class="h3">Snapshots</span>%s<span class="sp"></span><span class="small link">Open in Snapshots</span></div><div>%s%s%s%s%s</div>'
          '<div class="small t3 row" style="gap:7px;align-items:flex-start">%s<span>A whole-distribution backup stops Ubuntu while it is exported — 7 min 12 s last time — and starts it again.</span></div>'
          '<span class="sp"></span><div class="row"><span class="small t3">Enter opens the distribution page</span><span class="sp"></span>%s</div></div>')%(
          ic('square-terminal',18,style='color:var(--accent)'),bdg('ok','Running','circle-play'),ib('x','sm'),
          btn('Stop','square','sm'),btn('Terminal','square-terminal','sm'),btn('Back up now','play','sm'),btn('Restore…','archive-restore','sm'),
          kv([('System','Ubuntu 24.04.3 LTS <span class="t3 small">· systemd on</span>'),('Default user','andreas <span class="t3 small">· uid 1000</span>'),
              ('Disk','<span class="mono small">38.4 GB</span> <span class="t3 small">on disk ·</span> <span class="mono small">31.2 GB</span> <span class="t3 small">used inside</span>'),
              ('Location','<span class="mono small">C:\\Users\\Andreas\\…\\Ubuntu\\ext4.vhdx</span>'),
              ('In job','<span class="link">Ubuntu (WSL)</span> <span class="t3 small">· Sundays at 03:00 · whole distribution</span>')],'88px 1fr','gap:7px 12px'),
          pill(5),sn('Sun 6 Dec 03:00','31.2 GB','3.1 GB new'),sn('Sun 29 Nov 03:00','30.8 GB','2.4 GB new'),sn('Sun 22 Nov 03:00','30.1 GB','1.9 GB new'),sn('Sun 15 Nov 03:00','29.7 GB','2.2 GB new'),sn('Sun 8 Nov 03:00','29.4 GB','first backup'),
          ic('info',13,style='margin-top:2px'),btn('Open distribution','arrow-right','ghost sm'))
    hdr=('<span class="h2">Distributions</span>%s<span class="small t3">WSL 2.6.1 · kernel 6.6.87</span><span class="sp"></span>%s%s%s%s<span class="vsep"></span>%s'
         %(pill(2),flt('All',2,True),flt('Running',1,dot='ok'),flt('Stopped',1),flt('Never backed up',1,dot='warn'),btn('Back up distribution…','archive','pri')))
    left='<div style="flex:1;min-width:0;display:flex;flex-direction:column">%s%s</div>'%(tb,ut)
    return window(panel(hdr,'<div class="row" style="gap:12px;align-items:stretch;flex:1;min-height:0">%s%s</div>'%(left,pane if sel_row==0 else '')),'wsl','Search distributions',overlay=overlay)

# ---------------------------------------------------------------- 11 WSL backup sheet
def wsl_backup_sheet():
    def rw(label,ctrl,help=''):
        return '<div class="row" style="gap:10px;min-height:30px"><div style="flex:1;min-width:0"><div style="font-size:13.5px">%s</div>%s</div>%s</div>'%(label,('<div class="help" style="margin:0">%s</div>'%help) if help else '',ctrl)
    inner=('<div style="margin:10px 0 2px 26px;display:flex;flex-direction:column;gap:10px">%s'
           '<div style="padding:10px 12px;border-radius:8px;background:var(--canvas);border:1px solid var(--b-subtle);display:flex;flex-direction:column;gap:8px">%s%s%s</div></div>')%(
           banner('warn','<b class="strong">proxyman-dev has to be stopped while it is exported.</b> It is stopped now. If it is running when a backup starts, everything running inside it is closed first — terminals, servers, editors connected to it. The export takes about 1½ minutes for 4.8 GB on this PC.').replace('class="banner warn"','class="banner warn" style="font-size:13px;line-height:18px"'),
           rw('If it is in use when a scheduled backup starts',combo('Wait up to 30 min, then skip',style='font-size:13px;height:28px')),
           rw('Start it again afterwards','<span class="row" style="gap:8px"><span class="small t3">only if it was running</span>%s</span>'%tog(True)),
           rw('Staging folder <span class="mono small t2">D:\\superbackup-staging</span>','<span class="small c-ok row" style="gap:6px">%s 412 GB free</span>'%ic('check',13),'The export is written here first, backed up, then deleted. Needs 4.8 GB.'))
    inner2=('<div class="row small t2" style="margin:8px 0 0 26px;gap:8px">%s%s<span class="link">Choose folders…</span></div>')%(chip('/home/andreas · 2.9 GB','folder'),chip('/etc · 11 MB','folder'))
    left=('<div style="width:572px;flex:none;display:flex;flex-direction:column;gap:8px"><div class="sect" style="margin:0">What to back up</div>%s%s</div>')%(
        optcard('The whole distribution','Everything inside it: installed programs, settings, every user’s files. Restores as a complete, working distribution under any name.',True,inner=inner,badge='<span class="mono small t2" style="font-weight:400;margin-left:6px">4.8 GB</span>'),
        optcard('Only chosen Linux folders','Copies the folders while the distribution keeps running, with Linux owners, permissions and links kept. Restores files into a distribution; it cannot rebuild the distribution itself.',inner=inner2))
    def dest(on,icon,name,note,cls='t3'):
        return '<div class="row" style="height:34px;gap:10px;padding:0 12px;border-top:1px solid var(--b-subtle)">%s%s<span>%s</span><span class="sp"></span><span class="small %s">%s</span></div>'%(chk(on),ic(icon,15,style='color:var(--t2)'),name,cls,note)
    right=('<div style="flex:1;min-width:0;display:flex;flex-direction:column;gap:12px"><div class="sect" style="margin:0">Where and when</div>%s'
           '<div><div class="lbl" style="font-weight:500;font-size:13px;margin-bottom:4px">Send it to</div><div class="tbl"><div style="margin-top:-1px">%s%s</div></div></div>'
           '<div class="row" style="gap:12px;align-items:flex-start"><div style="flex:1"><div class="lbl" style="font-weight:500;font-size:13px;margin-bottom:4px">Schedule</div>%s</div><div style="flex:1"><div class="lbl" style="font-weight:500;font-size:13px;margin-bottom:4px">Keep</div>%s</div></div>'
           '<div class="small t3 row" style="gap:7px;align-items:flex-start">%s<span>Encrypted on this PC before it is sent. Later runs upload only the parts of the distribution that changed.</span></div></div>')%(
           field('Job name','proxyman-dev (WSL)',mono=False),
           dest(True,'cloud','OneDrive','18 GB free'),dest(True,'database','StorJ','no limit set'),
           combo('Weekly · Sundays at 03:30',style='width:100%;font-size:13px'),combo('4 weekly · 6 monthly',style='width:100%;font-size:13px'),ic('lock',13,style='margin-top:2px'))
    body='<div class="row" style="gap:20px;align-items:flex-start">%s%s</div>'%(left,right)
    foot=('<span class="small t2">First run: about 1½ min of export · <b class="strong mono">4.8 GB</b> to upload, about 10 min at 8 MB/s</span><span class="sp"></span>%s%s%s'
          %(btn('Cancel'),btn('Create job'),btn('Create and back up now','play','pri foc')))
    m=modal('Back up proxyman-dev',body,foot,1000,220,96,icon='archive',sub='WSL 2 distribution · 6.2 GB on disk, 4.8 GB used inside · stopped')
    return wsl_list(overlay=m,sel_row=1)

# ---------------------------------------------------------------- 12 WSL restore as new distribution
def wsl_restore():
    tl=timeline('Snapshots',5,[
        ('This week',[('Sun 6 Dec 03:00','31.2 GB','',True)]),
        ('November',[('Sun 29 Nov 03:00','30.8 GB','',False),('Sun 22 Nov 03:00','30.1 GB','',False),('Sun 15 Nov 03:00','29.7 GB','',False),('Sun 8 Nov 03:00','29.4 GB','',False)])],
        '<span class="small t3">StorJ</span>')
    inner=('<div style="margin:10px 0 2px 26px;padding:12px;border-radius:8px;background:var(--canvas);border:1px solid var(--b-subtle);display:flex;flex-direction:column;gap:10px">'
           '<div style="width:260px">%s</div><div>%s</div>'
           '<div class="row" style="gap:10px;align-items:flex-start">%s<div style="flex:1"><div>Open it as <span class="strong">andreas</span>, as before</div><div class="help" style="margin:0">An imported distribution opens as root. superbackup sets the default user back by writing it to <span class="mono">/etc/wsl.conf</span>.</div></div></div>'
           '<div class="row" style="gap:20px"><span class="row">%s<span>Make it the default distribution</span></span><span class="row">%s<span>Start it when done</span></span></div></div>')%(
           field('Name','Ubuntu-2026-12-06','The name is free.'),field('Location','D:\\WSL\\Ubuntu-2026-12-06','Needs about 38 GB · D: has 412 GB free.',right=btn('Change…','','sm',style='height:30px')),tog(True),chk(False),chk(False))
    opts=(optcard('As a new distribution','Imports the snapshot under a new name, in a folder you choose. Ubuntu as it is today is not touched and keeps running.',True,inner=inner)+
          optcard('Replace Ubuntu','Unregisters Ubuntu and imports this snapshot in its place. <span style="color:var(--bad-t)">Everything changed inside Ubuntu since Sun 6 Dec 03:00 is deleted.</span> Asks you to type its name.',cls='dangerb',badge='<span class="bdg bad" style="height:18px;font-size:11px;padding:0 6px;vertical-align:1px">Destructive</span>')+
          optcard('Save the export file','Writes the snapshot as <span class="mono">Ubuntu-2026-12-06.tar</span> to a folder, to import by hand or on another PC with <span class="mono">wsl --import</span>.')+
          optcard('Copy single files out of it','Opens the snapshot in Restore, where files and folders can be copied to this PC or into a running distribution.'))
    def num(n,title,sub='',sz=''):
        return '<div class="stp"><span class="nn" style="width:18px;height:18px;border-radius:9px;background:var(--raised);border:1px solid var(--b-subtle);display:inline-flex;align-items:center;justify-content:center;font:600 11px/14px var(--ui);color:var(--t2);flex:none;margin-top:1px">%d</span><div style="min-width:0"><div>%s</div>%s</div><span class="sz">%s</span></div>'%(n,title,('<small>%s</small>'%sub) if sub else '',sz)
    right=('<div class="card" style="padding:12px 16px"><div class="h3" style="margin-bottom:4px">What will happen</div><div class="steps">%s%s%s%s%s</div></div>'
           '<div class="card" style="padding:12px 16px"><div class="h3" style="margin-bottom:4px">Checked before anything is written</div><div class="steps">%s%s%s</div></div>'
           '<div class="small t3 row" style="gap:7px;align-items:flex-start">%s<span>Snapshot <span class="mono">k7b02d5e91f3</span> · whole distribution · Ubuntu 24.04.3 LTS · exported while stopped.</span></div>')%(
           num(1,'Download from StorJ','to D:\\superbackup-staging · about 1 h 5 min at 8 MB/s','31.2 GB'),
           num(2,'Import as <span class="mono small">Ubuntu-2026-12-06</span>','WSL 2 · about 6 min'),
           num(3,'Set the default user to andreas'),
           num(4,'Start it once to check it opens, then stop it'),
           num(5,'Delete the staging copy'),
           will('circle-check','c-ok','The name is free'),will('circle-check','c-ok','D: has room for both steps','69 GB needed while importing · 412 GB free'),
           will('circle-check','c-ok','Ubuntu is not touched','it can stay running throughout'),ic('info',13,style='margin-top:2px'))
    return restore_page('wsnap',['Snapshots','Ubuntu','Sun 6 Dec 03:00'],chip('WSL distribution · job Ubuntu (WSL)','square-terminal'),tl,opts,right,
                        'This restore adds one distribution. Ubuntu and proxyman-dev are not changed.','Restore as a new distribution','Search snapshots')

FRAMES=[
 (7,'Back up containers — what to include, and how consistent',
  'Opened from the selection bar. Left: one block per container, each a short list of <b>plain checkboxes with sizes</b> — configuration (always, locked on), the image (Full copy or Reference only), named volumes (all, some or none), bind-mounted host folders (off; they belong to a folder job and the row says which one already covers it), and compose files. Collapsed blocks summarise in one line. Right: the consistency choice <b>in human words</b>. “Stop” is the default and says how much downtime to expect; “Copy while it runs” carries a permanent amber warning; a <b>known database image</b> is always stopped for its copy and the note says so. Step 2 picks destinations and a schedule, and the result is an ordinary job.',
  backup_sheet),
 (8,'Jobs — a Containers job running',
  'Jobs gain a first column that says what kind of thing they back up, and source-type filter pills. A Containers job is an ordinary row; its details pane shows the run <b>container by container, step by step</b>: what is done, which volume is being copied right now, what waits. Because “Stop” was chosen, the pane says in amber that proxyman-dev-1 is down, why, for how long, and that stopping the run starts it again. Per-destination progress stays at the bottom as on every other job.',
  jobs_running),
 (9,'Restore a container — snapshot picked, options shown',
  'Reached from a container’s Backups tab, a volume’s pane, or Containers → Snapshots (which also lists containers that no longer exist). Left: the snapshot timeline. Middle: <b>five ways to restore</b>, safest first — as a new container (default), replace the existing one (red, typed confirmation), volumes only, image only, or plain files to a folder. Right: exactly <b>what will be created</b> and what already exists and is reused, then the pre-flight checks. The port conflict is found before anything is written and offers two ways out. The footer repeats in one sentence what the restore will and will not touch.',
  restore_container),
 (10,'WSL — Distributions',
  'The same structure as Containers: a table with state, size and last backed up, the same row buttons (start or stop, open terminal, back up, restore), the same details pane. The default distribution carries a badge. <b>Utility distributions</b> created by Docker Desktop and Rancher Desktop sit in their own block below, dimmed, with a lock instead of a checkbox and one sentence on where their contents are really backed up. This whole group is absent on Linux and macOS.',
  wsl_list),
 (11,'WSL — back up a distribution',
  'Two honest choices. <b>The whole distribution</b> restores as a working system but must be stopped while it is exported: the amber note says so, says what gets closed, and gives a time measured on this PC; the rows under it decide what a scheduled run does if the distribution is busy, and show the staging folder with the room it needs. <b>Only chosen Linux folders</b> runs live and restores files only — the card says what it cannot do. Destination, schedule and retention are on the right so one sheet makes the job.',
  wsl_backup_sheet),
 (12,'WSL — restore a snapshot as a new distribution',
  'Same page as container restore. The default is the safe one: a new distribution with its own <b>name and location</b>; the original keeps running. The card handles the thing WSL gets wrong on import — the <b>default user</b> resets to root — by setting it back, and says how. Replace is red and needs the name typed. The right column lists the five steps with sizes and times, counts the staging copy in the disk-space check, and confirms the original is untouched.',
  wsl_restore),
]
