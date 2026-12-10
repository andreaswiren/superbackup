from sb import *
import f_a

# ---------------------------------------------------------------- settings shell
CATS=[('App',[('General','sliders-horizontal'),('Appearance','palette'),('Notifications','bell'),('Updates','download')]),
      ('Backups',[('Vault & security','lock-keyhole'),('Bandwidth','gauge'),('Backup engine','package')]),
      ('Integrations',[('Containers & WSL','container'),('Terminal','square-terminal')]),
      ('System',[('Machine service','server-cog'),('Advanced','wrench'),('About','info')])]
def settings_page(sel, title, desc, content):
    sn='<div class="subnav" style="width:196px">'
    for g,items in CATS:
        sn+='<div class="navg" style="padding-left:8px">%s</div>'%g
        for lab,icn in items:
            sn+='<div class="nav%s">%s<span>%s</span></div>'%(' sel' if lab==sel else '',ic(icn),lab)
    sn+='</div>'
    head='<div style="margin:6px 0 14px"><div class="h2">%s</div><div class="small t2" style="margin-top:2px;max-width:720px">%s</div></div>'%(title,desc)
    hdr='<span class="h2">Settings</span><span class="sp"></span><span class="small t3">Changes apply immediately</span>'
    return window(panel(hdr,'<div class="row" style="align-items:stretch;flex:1;min-height:0;gap:0">%s<div style="flex:1;min-width:0">%s%s</div></div>'%(sn,head,content)),'settings','Search settings')
def card(icon, title, rows, first=''):
    return '<div class="setc"><div class="hd">%s<div class="strong">%s</div><span class="sp"></span>%s</div>%s</div>'%(ic(icon,18),title,first,''.join(rows))
def rw(label, ds, ctrl):
    return '<div class="rw"><div style="flex:1;min-width:0"><div>%s</div>%s</div>%s</div>'%(label,('<div class="ds">%s</div>'%ds) if ds else '',ctrl)
def seg(items, sel):
    return '<span class="seg">%s</span>'%''.join('<span%s>%s</span>'%(' class="sel"' if i==sel else '',l) for i,l in enumerate(items))

# ---------------------------------------------------------------- 13 settings: containers & wsl
def settings_containers():
    def ctx(name,ep,state,cur=False):
        s=st('run',state) if cur else st('stop',state)
        return ('<div class="row small" style="height:30px;gap:10px;border-top:1px solid var(--b-subtle);padding:0 2px">%s<span class="mono %s" style="width:96px;flex:none">%s</span><span class="mono t3 el" style="flex:1">%s</span>%s</div>'
                %(rad(cur),'' if cur else 't2',name,ep,s))
    docker=card('container','Docker engine',[
        rw('Show the Containers section','Auto shows it when an engine is found on this PC.',seg(['Auto','Always','Never'],0)),
        rw('Follow the docker command’s current context','When <span class="mono">docker context use</span> changes it, superbackup follows.',tog(True)),
        '<div style="margin-top:10px">%s%s%s</div>'%(ctx('default','npipe:////./pipe/docker_engine','Not running'),ctx('desktop-linux','npipe:////./pipe/dockerDesktopLinuxEngine','Running · 6 containers',True),ctx('podman','npipe:////./pipe/podman-machine-default','Not running')),
        '<div class="row" style="margin-top:8px"><span class="small t3">Jobs remember the context they were made on.</span><span class="sp"></span>%s</div>'%btn('Test connection','plug','sm')])
    backups=card('shield-check','Container backups',[
        rw('While a container’s volumes are copied','The default for new jobs. Each job can choose its own.',combo('Stop the container — safest',style='font-size:13px')),
        rw('Always stop known databases','postgres, mysql, mariadb, mongo, redis and 9 more. <span class="link">Edit the list…</span>',tog(True)),
        rw('Give a container this long to stop','After that it is left running and the run reports it.',combo('30 seconds',style='font-size:13px')),
        rw('In a backup, keep images as','Images built on this PC are always kept in full.',seg(['Reference only','Full copy'],0))])
    wsl=card('square-terminal','WSL',[
        rw('Show the WSL section','Auto shows it when WSL is installed. Windows only.',seg(['Auto','Always','Never'],0)),
        rw('Leave out distributions managed by other apps','Found: <span class="mono">docker-desktop</span>, <span class="mono">rancher-desktop</span>. They are listed, dimmed, and never backed up.',tog(True)),
        rw('If a distribution is in use when a scheduled backup starts','A whole-distribution backup has to stop it.',combo('Wait up to 30 min, then skip',style='font-size:13px')),
        rw('Start it again afterwards','Only if it was running before the backup.',tog(True))])
    staging=card('folder-open','Staging folder',[
        '<div class="row" style="margin-top:10px"><div class="inp" style="flex:1"><span class="mono el" style="font-size:13px">D:\\superbackup-staging</span></div>%s</div>'%btn('Change…','','',''),
        '<div class="ds" style="margin-top:8px">Whole-distribution exports and full image copies are written here first, backed up, then deleted. It needs room for the largest one.</div>',
        '<div style="margin-top:10px"><div class="bar h8"><i style="width:56%%;background:var(--t3)"></i></div><div class="row small" style="margin-top:6px"><span class="t2">Largest item: <span class="mono">31.2 GB</span> (Ubuntu)</span><span class="sp"></span><span class="c-ok row" style="gap:6px">%s<span class="mono">412 GB</span> free on D:</span></div></div>'%ic('check',13),
        rw('Delete staging files after every run','Off keeps the last export, which makes the next run faster to compare.',tog(True))])
    cols='<div class="row" style="gap:12px;align-items:flex-start"><div style="flex:1;min-width:0">%s%s</div><div style="flex:1;min-width:0">%s%s</div></div>'%(docker,backups,wsl,staging)
    return settings_page('Containers & WSL','Containers & WSL','Which Docker engine superbackup talks to, how containers and distributions are copied safely, and where large exports are staged.',cols)

# ---------------------------------------------------------------- 14 settings: vault & security
def settings_vault():
    c=''
    c+=card('lock-open','The vault is unlocked',[
        rw('Lock automatically after','Counted from the last time you used the window. 0 locks as soon as the window closes.',combo('30 minutes',style='font-size:13px')),
        rw('Store the vault key in Windows Credential Manager','Lets scheduled backups run while the vault is locked. Anything running as you can then ask Windows for the key.',tog(False))],
        first='<span class="small t2">Locks in 30 min</span>'+btn('Lock now','lock','sm',kbd='Ctrl+L')).replace('<div class="strong">','<div class="strong" style="color:var(--ok-t)">')
    c+=('<div class="setc"><div class="hd">%s<div><div class="strong">Passkeys</div><div class="ds">Unlock with a security key or your fingerprint instead of typing the passphrase. The passphrase always still works.</div></div><span class="sp"></span>%s</div>'
        '<div class="rw">%s<div style="flex:1"><div>YubiKey on my keyring</div><div class="ds">Added 14 Nov · last used today 08:12</div></div>%s</div></div>')%(
        ic('fingerprint-pattern',18),btn('Add a passkey','plus','sm'),ic('key-round',16,style='color:var(--t2)'),btn('Remove','','sm ghost'))
    c+=card('key-round','Master passphrase and keys',[
        rw('Master passphrase','Changing it re-wraps the vault. No repository needs re-creating.',btn('Change…','','sm')),
        rw('Encryption keys','A sealed file that opens your backups on another computer. Keep it somewhere that is not this PC.',btn('Export encryption keys…','download','sm')),
        rw('Vault backups','3 copies in <span class="mono">%AppData%\\superbackup\\vault-backups</span> · newest 9 Dec',btn('Open folder','folder-open','sm ghost')+btn('Restore a backup…','','sm'))])
    c+=card('eye','While the vault is locked',[
        '<div class="row" style="gap:24px;margin-top:8px;align-items:flex-start"><div style="flex:1"><div class="small t3" style="margin-bottom:4px">Still works</div><div class="small t2">Looking at jobs, containers, distributions and snapshots · starting and stopping containers · opening a terminal · editing a job</div></div>'
        '<div style="flex:1"><div class="small t3" style="margin-bottom:4px">Needs unlocking</div><div class="small t2">Running a backup · restoring · testing a destination · showing a hidden environment value</div></div></div>'])
    c+=('<div class="setc"><div class="hd">%s<div><div class="strong">Reset the vault</div><div class="ds">Destroys every stored secret. Repositories whose passphrase was generated here cannot be opened again without an export.</div></div><span class="sp"></span>%s</div></div>'
        %(ic('triangle-alert',18,style='color:var(--bad)'),btn('Reset and start over…','','sm dghost')))
    return settings_page('Vault & security','Vault & security','Every passphrase and key superbackup uses. Locking stops backups and restores; it never hides what is already on this PC.',c)

# ---------------------------------------------------------------- 15 new job: source chooser
def choice(icon, title, body, need, sel=False, off=False, tagl=''):
    return ('<div class="ch%s%s" style="min-height:138px"><div class="row" style="align-items:flex-start;gap:12px"><span class="ico">%s</span><div style="flex:1;min-width:0"><div class="row"><b>%s</b>%s<span class="sp"></span>%s</div><p style="margin-top:3px">%s</p></div></div>'
            '<div class="need">%s<span>%s</span></div></div>')%(' sel' if sel else '',' off' if off else '',ic(icon,18),title,tagl,ic('circle-check',16,style='color:var(--accent)') if sel else '',body,ic('scan-search',13,style='margin-top:1px'),need)
def new_job():
    hdr='%s<span class="sp"></span><span class="stepsnav"><b><span class="nn">1</span>What</b>%s<span class="row" style="gap:7px"><span class="nn">2</span>Choose and include</span>%s<span class="row" style="gap:7px"><span class="nn">3</span>Where and when</span></span><span class="sp"></span>%s%s'%(
        crumb(['Jobs','New job']),ic('chevron-right',13),ic('chevron-right',13),btn('Cancel','', 'ghost'),btn('Continue','arrow-right','pri'))
    def group(label, cards, n):
        return '<div class="sect" style="margin:16px 0 8px">%s</div><div style="display:grid;grid-template-columns:repeat(%d,1fr);gap:12px">%s</div>'%(label,n,''.join(cards))
    left=('<div style="flex:1;min-width:0"><div class="display" style="font-size:22px;line-height:30px;margin-top:6px">What do you want to back up?</div><div class="t2" style="margin-top:2px">One job backs up one kind of thing. You can make as many jobs as you like.</div>%s%s%s</div>')%(
        group('Files on this PC',[
            choice('folder','Folders','Any folders on this PC or an attached drive — documents, pictures, a whole user folder.','Nothing to set up. You pick the folders next.'),
            choice('folder-code','Dev workspace','A folder of source code. Leaves out what can be rebuilt: <span class="mono">node_modules</span>, <span class="mono">target</span>, <span class="mono">.venv</span> and 9 more.','Found C:\\Users\\Andreas\\workspace — already in the job Workspace.')],2),
        group('Containers · Docker on desktop-linux',[
            choice('container','Docker containers','Whole containers or a Compose project: how each is made, its image and its volumes, restored together.','6 containers found · proxyman (4) is in a job · 2 are in none.',sel=True),
            choice('database','Docker volumes','Only the data in named volumes, without the containers that use them.','10 volumes found · 6 are in no job · 2.2 GB.')],2),
        group('WSL',[
            choice('square-terminal','WSL distribution','A whole Linux distribution that restores as a working system, or chosen folders inside one.','2 distributions found · proxyman-dev has never been backed up.'),
            '<div class="ch off" style="min-height:138px;justify-content:center"><div class="row" style="gap:12px;align-items:flex-start"><span class="ico" style="border-style:dashed;background:none">%s</span><div><b style="font-weight:500">Not listed here?</b><p style="margin-top:3px">A kind appears when superbackup finds something of it on this PC. Turn Containers or WSL on by hand in <span class="link">Settings → Containers &amp; WSL</span>, or start from <span class="link">a copy of an existing job</span>.</p></div></div></div>'%ic('circle-help',18)],2))
    def nx(n,t,s):
        return '<div class="stp"><span class="nn" style="width:18px;height:18px;border-radius:9px;background:var(--raised);border:1px solid var(--b-subtle);display:inline-flex;align-items:center;justify-content:center;font:600 11px/14px var(--ui);color:var(--t2);flex:none;margin-top:1px">%d</span><div><div>%s</div><small>%s</small></div></div>'%(n,t,s)
    def fd(name,note,warn=False):
        return '<div class="row small" style="height:26px;gap:8px">%s<span class="mono">%s</span><span class="sp"></span><span class="%s">%s</span></div>'%(ic('container',13,style='color:var(--t2)'),name,'c-warn' if warn else 't3',note)
    right=('<div style="width:340px;flex:none;display:flex;flex-direction:column;gap:12px;margin-top:6px"><div class="card" style="padding:14px 16px"><div class="row">%s<span class="h3">Docker containers</span></div><div class="small t2" style="margin:6px 0 8px">What happens after Continue:</div><div class="steps">%s%s%s</div></div>'
           '<div class="card" style="padding:14px 16px"><div class="row"><span class="h3">Found on desktop-linux</span><span class="sp"></span><span class="small t3">6 containers</span></div><div style="margin-top:6px">%s%s%s</div>'
           '<div class="small t3" style="margin-top:8px">Choosing the Compose project instead of single containers also picks up services you add to it later.</div></div></div>')%(
           ic('container',16,style='color:var(--accent)'),
           nx(1,'Choose containers or a Compose project','Tick them in a list like the Containers screen.'),nx(2,'What to include, and how consistent','Configuration, image, volumes; stop, pause or copy live.'),nx(3,'Where and when','Destinations, schedule, how long to keep.'),
           fd('proxyman · 4 containers','in Proxyman stack'),fd('pg-scratch','in no job',True),fd('node-build','in no job',True))
    return window(panel(hdr,'<div class="row" style="gap:24px;align-items:flex-start;flex:1;min-height:0">%s%s</div>'%(left,right)),'jobs','Search jobs')

# ---------------------------------------------------------------- 16 job editor with sub-nav
def job_editor():
    hdr=('%s%s<span class="sp"></span>%s%s%s<span class="vsep"></span>%s%s'%(crumb(['Jobs','Proxyman stack']),'<span class="chip">%sContainers · desktop-linux</span>'%ic('container',13),
         btn('Run now','play'),btn('Preview','search','ghost'),ib('ellipsis'),btn('Discard','','ghost'),btn('Save changes','','pri')))
    items=[('Sources','container','proxyman · 4 containers',True,True),('Destinations','hard-drive','OneDrive · StorJ',False,False),('Schedule','calendar-clock','Daily at 02:00',False,False),
           ('Exclusions','filter-x','2 patterns inside volumes',False,False),('Retention','history','30 daily · 12 monthly',False,False),('Retry','rotate-cw','2 more tries, 10 min apart',False,False)]
    sn='<div class="subnav" style="width:232px">'
    for lab,icn,sub,sel,dirty in items:
        sn+=('<div class="nav%s" style="height:46px;align-items:flex-start;padding-top:6px">%s<div style="min-width:0;flex:1"><div class="row" style="gap:6px;line-height:18px">%s%s</div><div class="small %s el" style="font-weight:400">%s</div></div></div>'
             %(' sel' if sel else '',ic(icn,16,style='margin-top:1px'),lab,'<i class="dotc" style="background:var(--accent);width:6px;height:6px" title="Unsaved changes"></i>' if dirty else '','t2' if sel else 't3',sub))
    sn+='<div class="grow" style="flex:1"></div><div class="hr" style="margin:6px 0"></div><div class="nav" style="color:var(--bad-t)">%s<span>Delete job…</span></div></div>'%ic('trash-2',16,style='color:var(--bad)')
    head='<div style="margin:6px 0 12px"><div class="h2">Sources</div><div class="small t2" style="margin-top:2px">What this job backs up. A Containers job backs up one Compose project or a chosen set of containers on one engine.</div></div>'
    sel=('<div class="row" style="gap:10px;align-items:stretch;flex:none">%s%s</div>')%(
        '<div class="opt sel" style="flex:1"><i class="rad on" style="margin-top:2px"></i><div><b>The Compose project <span class="mono" style="font-weight:400">proxyman</span></b><small>Every service in it, now and later. A service you add to compose.yaml is backed up from its first run.</small></div></div>',
        '<div class="opt" style="flex:1"><i class="rad" style="margin-top:2px"></i><div><b>Chosen containers</b><small>Exactly the containers you tick. New ones are never added on their own.</small></div></div>')
    cols='minmax(0,1.2fr) 92px 132px minmax(0,1.3fr) 70px 86px 30px'
    def r(name,cfg,img,vols,size,cons,cls=''):
        return (['<span class="nm">%s<b class="link">%s</b></span>'%(ic('container',15,style='color:var(--t2)'),name),'<span class="small c-ok row" style="gap:6px">%s Always</span>'%ic('check',13),
                 '<span class="small t2">%s</span>'%img,'<span class="mono t2 el">%s</span>'%vols,'<span class="num">%s</span>'%size,'<span class="small t2">%s</span>'%cons,'<span class="ras">%s</span>'%ra('pencil','Change what is included')],cls)
    tb=table(cols,[th('Container'),th('Configuration'),th('Image'),th('Volumes'),th('Size',right=True),th('For the copy'),th('')],[
        r('proxyman-dev-1','','Full copy · 127.3 MB','proxyman_data, proxyman_certs','1.2 GB','Stopped · 40 s','hov'),
        r('proxyman-haproxy-1','','Reference only','proxyman_haproxy-run','212 KB','Stopped · 2 s'),
        r('proxyman-pebble-1','','Reference only','—','4 KB','Not stopped'),
        r('proxyman-challtestsrv-1','','Reference only','—','4 KB','Not stopped')],'flex:none;margin-top:12px')
    files=('<div class="row" style="margin-top:12px;gap:12px;align-items:stretch;flex:none">'
           '<div class="setc" style="flex:1;margin:0"><div class="hd">%s<div><div class="strong">Compose files</div><div class="ds">compose.yaml · compose.override.yaml · .env · Dockerfile — from C:\\Users\\Andreas\\workspace\\proxyman</div></div><span class="sp"></span>%s</div></div>'
           '<div class="setc" style="flex:1;margin:0"><div class="hd">%s<div><div class="strong">Host folders mounted into containers</div><div class="ds">1 found (<span class="mono">.\\ → /src</span>) · left to the job <span class="link">Workspace</span></div></div><span class="sp"></span>%s</div></div></div>')%(
           ic('file-code',18),tog(True),ic('folder',18),tog(False))
    cons=('<div class="setc" style="margin-top:12px;flex:none"><div class="hd">%s<div><div class="strong">While a container’s volumes are copied</div><div class="ds">Containers with no volumes are never stopped. Total downtime per run: about 42 s, one container at a time.</div></div><span class="sp"></span>%s</div></div>')%(
           ic('shield-check',18),combo('Stop the container — safest',style='font-size:13px'))
    dirty=('<div class="row" style="flex:none;height:44px;margin:14px 0 0;padding:0 14px;border:1px solid var(--accent);border-radius:8px;background:var(--accent-soft)">%s<span>1 unsaved change in <b class="strong">Sources</b>: the image of proxyman-dev-1 is now kept as a full copy.</span><span class="sp"></span>%s%s</div>')%(
           ic('pencil',15,style='color:var(--accent)'),btn('Discard','','sm ghost'),btn('Save changes','','sm pri',kbd='Ctrl+S'))
    return window(panel(hdr,'<div class="row" style="align-items:stretch;flex:1;min-height:0;gap:0">%s<div style="flex:1;min-width:0;display:flex;flex-direction:column">%s%s%s%s%s<span class="sp"></span>%s</div></div>'%(sn,head,sel,tb,files,cons,dirty)),'jobs','Search jobs')

# ---------------------------------------------------------------- 17 new destination chooser
def new_destination():
    hdr='%s<span class="sp"></span>%s%s'%(crumb(['Destinations','New destination']),btn('Cancel','','ghost'),btn('Continue','arrow-right','pri'))
    def row(icon,title,body,need,sel=False,extra='',status=None):
        stt=''
        if status: stt='<span class="small %s row" style="gap:6px;margin-top:4px">%s%s</span>'%(status[0],ic(status[1],13),status[2])
        return ('<div class="ch%s" style="flex-direction:row;gap:14px;padding:12px 14px;align-items:flex-start">%s<span class="ico">%s</span><div style="flex:1.1;min-width:0"><b>%s</b><p style="margin-top:2px">%s</p>%s</div>'
                '<div style="flex:1;min-width:0;padding-left:14px;border-left:1px solid var(--b-subtle);align-self:stretch"><div class="micro" style="margin-bottom:3px">Before you start</div><div class="small t2">%s</div>%s</div></div>')%(
                ' sel' if sel else '','<i class="rad%s" style="margin-top:9px"></i>'%(' on' if sel else ''),ic(icon,18),title,body,extra,need,stt)
    def g(label,sub,rows):
        return '<div class="row" style="align-items:flex-start;gap:16px;margin-top:14px"><div style="width:132px;flex:none;padding-top:12px"><div class="sect" style="margin:0 0 3px">%s</div><div class="small t3">%s</div></div><div style="flex:1;min-width:0;display:flex;flex-direction:column;gap:8px">%s</div></div>'%(label,sub,''.join(rows))
    presets=''.join(chip(x) for x in ['StorJ','Backblaze B2','AWS S3','Wasabi','Cloudflare R2','MinIO','Other…'])
    gways='<div class="row" style="gap:6px;margin-top:8px;flex-wrap:wrap"><span class="chip" style="border-color:var(--accent);color:var(--t1)">%sSign in with Google</span>%s</div>'%(ic('check',12,style='color:var(--accent)'),chip('Use the Drive app’s folder'))
    left=('<div style="flex:1;min-width:0"><div class="display" style="font-size:22px;line-height:30px;margin-top:6px">Where should backups go?</div><div class="t2" style="margin-top:2px">Every destination is encrypted before anything leaves this PC. A job can send to several.</div>%s%s%s%s</div>')%(
        g('On this PC','Fast, and yours.',[row('hard-drive','A folder on this PC or an external drive','An internal disk, a USB drive or a network share.','A folder with enough free space. Nothing to sign in to.',status=('t3','info','D: has 412 GB free · E: is not connected'))]),
        g('Cloud drive','A drive you already pay for.',[
            row('cloud','OneDrive','Written into your OneDrive folder; the OneDrive app uploads it.','OneDrive signed in on this PC.',status=('c-ok','check','Found C:\\Users\\Andreas\\OneDrive · 18 GB free · already a destination')),
            row('cloud-upload','Google Drive','Sign in with Google, or use the folder the Google Drive app keeps on this PC.','A Google account. Signing in opens your browser once; superbackup can only see files it created.',sel=True,extra=gways,status=('t3','info','Google Drive app not found — sign-in is the way here'))]),
        g('Object storage','Built for backups; pay for what you use.',[row('database','S3-compatible storage','A bucket at any provider that speaks S3.','An access key and secret from the provider, and a bucket (or permission to create one).',extra='<div class="row" style="gap:6px;margin-top:8px;flex-wrap:wrap">%s</div>'%presets,status=('c-ok','check','Saved provider: StorJ — 1 destination uses it'))]),
        g('Second copy','For the copy that saves you.',[row('copy-check','A copy of another destination','Keeps an identical second copy of a destination you already have, brought up to date after each backup.','An existing destination to copy from, and any of the kinds above to copy to.',status=('t3','info','You have 2 destinations: OneDrive, StorJ'))]))
    def d(icon,name,kind,note):
        return '<div class="row" style="height:44px;gap:10px;border-top:1px solid var(--b-subtle)">%s<div style="min-width:0;flex:1"><div>%s</div><div class="small t3 el">%s</div></div><span class="small c-ok row" style="gap:5px">%s%s</span></div>'%(ic(icon,16,style='color:var(--t2)'),name,kind,ic('circle-check',13),note)
    right=('<div style="width:316px;flex:none;display:flex;flex-direction:column;gap:12px;margin-top:6px"><div class="card" style="padding:14px 16px 6px"><div class="row" style="margin-bottom:8px"><span class="h3">You already have</span><span class="sp"></span>%s</div>%s%s</div>'
           '%s<div class="small t3 row" style="gap:7px;align-items:flex-start">%s<span>Storage providers — saved access keys such as StorJ — are now a tab inside Destinations.</span></div></div>')%(
           pill(2),d('cloud','OneDrive','Cloud drive · 18 GB free','Verified'),d('database','StorJ','Object storage · copy of OneDrive','Verified'),
           banner('info','<b class="strong">Both of your copies are in the cloud.</b> A folder on a second disk or an external drive makes restores fast and works with no internet.','lightbulb').replace('class="banner info"','class="banner info" style="font-size:13px;line-height:18px"'),ic('info',13,style='margin-top:2px'))
    return window(panel(hdr,'<div class="row" style="gap:24px;align-items:flex-start;flex:1;min-height:0">%s%s</div>'%(left,right)),'destinations','Search destinations')

# ---------------------------------------------------------------- 18 states
def state_card(title, icon, head, body, actions, foot='', tone=''):
    col={'':'var(--t2)','bad':'var(--bad)','warn':'var(--warn)'}[tone]
    return ('<div style="width:714px"><p class="scap">%s</p><div class="standalone" style="height:232px;display:flex;flex-direction:column"><div class="empty" style="padding:0 20px;gap:6px"><div class="eico" style="color:%s;width:48px;height:48px;border-radius:12px">%s</div><div class="h2">%s</div><p class="small" style="font-size:13px;line-height:18px;max-width:580px">%s</p><div class="row" style="margin-top:6px">%s</div>%s</div></div></div>'
            %(title,col,ic(icon,24),head,body,actions,('<div class="small t3" style="margin-top:4px;max-width:580px">%s</div>'%foot) if foot else ''))
def states():
    def ctx(name,ep,state):
        return '<div class="row small" style="height:30px;gap:10px;border-top:1px solid var(--b-subtle);padding:0 12px">%s<span class="mono t2" style="width:104px;flex:none;text-align:left">%s</span><span class="mono t3 el" style="flex:1;text-align:left">%s</span>%s</div>'%(rad(False),name,ep,st('stop',state))
    main=('<div class="empty"><div class="eico" style="color:var(--bad)">%s</div><div class="h1">Docker Desktop is not running</div>'
          '<p>The Docker context <span class="mono">desktop-linux</span> is selected, but nothing answers at <span class="mono">npipe:////./pipe/dockerDesktopLinuxEngine</span>. Start Docker Desktop, then try again.</p>'
          '<div class="row" style="margin-top:8px">%s%s%s</div>'
          '<div class="tbl" style="width:560px;margin-top:22px"><div class="row" style="height:34px;padding:0 12px"><span class="h3">Other engines on this PC</span><span class="sp"></span><span class="small t3">pick one to use it instead</span></div>%s%s</div>'
          '<div class="row small t2" style="gap:18px;margin-top:20px"><span class="row" style="gap:7px">%sScheduled container backups are skipped, not failed, while the engine is off</span><span class="row" style="gap:7px">%s<span><span class="link">14 snapshots</span> can still be restored to a folder</span></span></div></div>')%(
          ic('unplug',28),btn('Start Docker Desktop','play','pri lg'),btn('Try again','refresh-cw','lg',kbd='F5'),btn('Open a terminal','square-terminal','ghost lg'),
          ctx('default','npipe:////./pipe/docker_engine','Not running'),ctx('podman','npipe:////./pipe/podman-machine-default','Not running'),
          ic('calendar-clock',14,style='color:var(--t3)'),ic('gallery-vertical-end',14,style='color:var(--t3)'))
    hdr='<span class="h2">Containers</span><span class="small t3">context desktop-linux</span><span class="sp"></span>%s'%btn('Back up containers…','archive','dis')
    w=window(panel(hdr,main),'containers','Search containers',docker='stopped',event='09:41 Docker engine desktop-linux stopped answering')
    cards=('<div class="sub" style="margin-top:22px">Smaller states of the same screens, drawn as the content panel alone</div><div class="states" style="gap:12px;flex-wrap:wrap">%s%s%s%s</div>')%(
        state_card('WSL is not installed (reached from New job, or with the WSL section set to Always)','square-terminal','WSL is not installed on this PC','There are no Linux distributions to back up. WSL is a Windows feature; installing it needs administrator rights and a restart.',
                   btn('Install WSL in a terminal…','square-terminal','sm')+btn('Hide the WSL section','','sm ghost'),'Runs <span class="mono">wsl --install</span> in an elevated terminal tab, where you can watch it.'),
        state_card('Docker is not installed (no docker command, no engine pipe)','container','No Docker engine was found','superbackup backs up containers from Docker Desktop, Rancher Desktop, Podman’s Docker socket or Docker Engine. Install one, or point at an engine by address.',
                   btn('Look again','refresh-cw','sm')+btn('Enter an engine address…','','sm ghost'),'The Containers section stays hidden until an engine is found. This card is reachable from New job and Settings.'),
        state_card('Permission denied on the engine pipe','shield-alert','Windows will not let superbackup talk to Docker','The engine at <span class="mono">npipe:////./pipe/docker_engine</span> is running but refused the connection. Your account is probably not in the <span class="mono">docker-users</span> group.',
                   btn('Show how to fix it','book-open','sm')+btn('Try again','refresh-cw','sm ghost'),'superbackup never asks for administrator rights to read containers.','warn'),
        state_card('No containers on a running engine','container','No containers on desktop-linux yet','Containers made with <span class="mono">docker run</span> or <span class="mono">docker compose up</span> appear here within a second or two. 10 images and 10 volumes are on this engine.',
                   btn('Open a terminal','square-terminal','sm')+btn('Go to Volumes','database','sm ghost')))
    locked=('<div class="sub" style="margin-top:22px">Vault locked — the list still works; only the actions that need a key are held back</div><div class="standalone" style="width:1440px;max-width:none;padding:14px 20px">'
            '<div class="banner warn" style="align-items:center">%s<span style="flex:1"><b class="strong">The vault is locked.</b> You can look around, start and stop containers and open a terminal. Backing up and restoring need it unlocked.</span>%s</div>'
            '<div class="row" style="margin-top:12px;gap:8px"><span class="h2">Containers</span>%s<span class="sp"></span>%s%s%s<span class="vsep"></span><span class="btn dis" title="Unlock the vault to back up">%sBack up containers…</span></div></div>')%(
            ic('lock',16),btn('Unlock…','lock-open','sm'),pill(6),flt('All',6,True),flt('Running',5,dot='ok'),flt('Stopped',1),ic('lock',16))
    return w+cards+'<div class="scroll">'+locked+'</div>'

# ---------------------------------------------------------------- 19 collapsed sidebar at 1000px
def collapsed():
    cols='20px minmax(0,1.3fr) minmax(0,1.2fr) 120px 104px 146px'
    def r(sel,name,image,state,last,running=True):
        acts='<span class="ras">%s%s%s%s%s</span>'%(ra('square','Stop') if running else ra('play','Start','go'),ra('rotate-cw','Restart','' if running else 'off'),ra('scroll-text','Logs'),ra('square-terminal','Open terminal','' if running else 'off'),ra('archive','Back up…','acc'))
        lc=('<span class="small t2">%s</span>'%last) if last!='Never' else '<span class="small c-warn">Never</span>'
        return ([chk(sel),'<span class="nm"><b class="link">%s</b></span>'%name,'<span class="mono t2 el">%s</span>'%image,state,lc,acts],'sel' if sel else '')
    rows=[f_a.grp('proxyman',4,chip('Proxyman stack','repeat')),
          r(False,'proxyman-dev-1','proxyman-dev:latest',st('run','Running · 2 h'),'Today 02:00'),
          r(False,'proxyman-haproxy-1','haproxy:3.0',st('run','Running · 2 h'),'Today 02:00'),
          r(False,'proxyman-pebble-1','ghcr.io/…/pebble:latest',st('run','Running · 2 h'),'Today 02:00'),
          r(False,'proxyman-challtestsrv-1','ghcr.io/…/pebble-challtestsrv:latest',st('run','Running · 2 h'),'Today 02:00'),
          f_a.grp('Not in a Compose project',2),
          r(False,'pg-scratch','postgres:17-alpine',st('run','Running · 3 d'),'Never'),
          r(False,'node-build','node:24-trixie-slim',st('exit','Exited (0) · 6 h'),'Never',False)]
    tb=table(cols,[chk(False),th('Name',sort=True),th('Image'),th('State'),th('Last backed up'),th('Actions',right=True)],rows,'flex:none')
    hdr='<span class="h2">Containers</span>%s<span class="sp"></span>%s%s%s<span class="vsep"></span>%s'%(pill(6),flt('All',6,True),flt('Running',5,dot='ok'),flt('Never backed up',2,dot='warn'),btn('Back up…','archive','pri'))
    foot='<div class="row small t3" style="margin-top:10px;flex:none">Ports and Volumes are hidden at this width; they are in the row tooltip and on the container page.</div>'
    tip='<div class="tip" style="left:62px;top:664px"><b class="strong">Docker</b> <span class="mono t2">desktop-linux</span> <span class="t3">· 5 of 6 running</span> &nbsp; <b class="strong">WSL</b> <span class="t3">· 1 of 2 running</span></div>'
    w=window(panel(hdr,tb+foot),'containers','Search containers',width=1000,collapsed=True,overlay=tip)
    return w.replace('<div class="win" style="width:1000px"','<div class="win" style="width:1000px;height:760px"',1).replace('<div class="nav" title="Docker:','<div class="nav" style="background:var(--rail-sel)" title="Docker:',1)

FRAMES=[
 (13,'Settings — sub-navigation, “Containers &amp; WSL”',
  'Settings becomes a small app of its own: a left list of <b>twelve categories in four groups</b> and, on the right, cards whose rows each hold one setting — label, one line of explanation, control at the right edge. This category decides which engine superbackup talks to (it lists the three contexts on this PC and follows the docker command by default), the <b>default consistency mode</b> and the always-stop-databases rule, how images are kept, the <b>staging folder</b> with the room it needs against the room there is, and the WSL rules including leaving utility distributions out. The two “Show the … section” rows are the discoverable way to turn a hidden section on.',
  settings_containers),
 (14,'Settings — “Vault &amp; security”',
  'The same layout with one column of cards. The first card is the state and the one action; then locking, passkeys, the passphrase and keys, and the reset — destructive, last, red. One card is new: <b>“While the vault is locked”</b> says in two short lists what keeps working (looking at containers, starting and stopping them, opening a terminal) and what waits for an unlock (backing up, restoring, showing a hidden value).',
  settings_vault),
 (15,'New job — “What do you want to back up?”',
  'New job starts with the kind of thing, not a blank form. Five cards in three groups, each with one sentence and a line of <b>what was actually found on this PC</b> — so “Docker containers” already says 2 of 6 are in no job. The right column previews the three steps for the selected kind and lists the candidates. Kinds that do not exist here are not shown as dead cards; the last tile says where to turn one on.',
  new_job),
 (16,'Job editor — sub-navigation instead of one long page',
  'The editor keeps the job’s name and actions in the header and moves its six parts into a <b>left list where every item shows its current value</b>, so the whole job can be read without opening anything. Sources for a Containers job: the project-or-chosen-containers choice, one row per container with what is kept of it and how long it is stopped, compose files, and bind-mounted folders. A dot marks a section with unsaved changes and the bar at the bottom says what changed.',
  job_editor),
 (17,'New destination — a structured chooser',
  'Four groups down the left — <b>On this PC, Cloud drive, Object storage, Second copy</b> — and one row per kind. Each row has a “Before you start” column that says what is needed and, underneath, what superbackup already found: the OneDrive folder, a saved StorJ provider, which disk has room. Google Drive shows its two ways to connect; S3 shows provider presets. The right column lists what you have and points out, gently, that both copies are in the cloud.',
  new_destination),
 (18,'States — engine not running, WSL not installed, and others',
  'When the selected engine does not answer, the section stays in the sidebar with its counts removed and an <b>“off”</b> chip; the engine card and the status bar turn red; the screen offers <b>Start Docker Desktop, then Try again</b>, lists the other engines, and says what the outage does to scheduled backups and what still works. Below: WSL not installed, no engine installed, permission denied on the pipe, an empty engine, and the vault-locked banner.',
  states),
 (19,'Sidebar collapsed to icons — a 1000px-wide window',
  'Below 1100px the sidebar becomes a 56px strip: icons only, group headers become hairlines, counts move into tooltips, the machine name becomes two letters, and the engine card becomes one icon with a status dot (its tooltip is shown). The top bar drops the product name and the auto-lock countdown; the status bar keeps only what fits. The table drops its lowest-priority columns — Ports and Volumes — before it lets any text collide.',
  collapsed),
]
