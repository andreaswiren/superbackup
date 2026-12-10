from icons import ic
from shell import *

# ---------- 1 Dashboard ----------
def job_card(name, badge, meta, body, spine):
    return ('<div class="card" style="height:96px;padding:12px 14px 12px 17px;position:relative;display:flex;flex-direction:column;gap:6px">'
            '<i style="position:absolute;left:0;top:10px;bottom:10px;width:3px;border-radius:0 2px 2px 0;background:var(--%s)"></i>'
            '<div class="row"><span class="h2">%s</span>%s<span class="sp"></span>%s</div>'
            '<div class="small t3">%s</div><div class="row" style="margin-top:auto">%s</div></div>')%(spine,name,badge,ib('ellipsis','sm'),meta,body)
def chip(icon,label,dot=False):
    return '<span class="chip">%s%s%s</span>'%(ic(icon,14),label,'<i style="width:6px;height:6px;border-radius:3px;background:var(--bad);margin-left:2px"></i>' if dot else '')
def dashboard():
    hdr='<span class="h2">Dashboard</span><span class="sp"></span>%s%s'%(btn('Back up now','play','pri'),ib('ellipsis'))
    bars=''.join('<i style="width:10px;height:%dpx;border-radius:2px;background:var(--%s);display:block"></i>'%(h,c) for h,c in [(8,'track'),(20,'ok'),(18,'ok'),(22,'ok'),(16,'ok'),(24,'ok'),(26,'bad')])
    days=''.join('<span style="width:10px;text-align:center">%s</span>'%d for d in 'FSSMTWT')
    summ=('<div class="row" style="gap:12px;align-items:stretch;flex:none">'
      '<div class="card row" style="flex:1;gap:14px;height:88px">%s<div><div class="h2">Backing up</div><div class="small t2">1 of 3 jobs running</div></div></div>'
      '<div class="card" style="flex:1;height:88px;padding:12px 16px"><div class="micro">Next scheduled run</div><div class="h2" style="margin-top:2px">in 3 hours</div><div class="small t2">Documents · today 04:30</div></div>'
      '<div class="card row" style="flex:1;height:88px;gap:18px;padding:12px 16px"><div><div class="micro">Last 7 days</div><div class="row" style="gap:4px;align-items:flex-end;height:30px;margin-top:4px">%s</div><div class="row micro" style="gap:4px;margin-top:2px">%s</div></div>'
      '<div><div class="h2 mono">7.3 GB</div><div class="small t2">13 runs, 1 failed</div></div></div></div>')%(ic('refresh-cw',28,'c-acc'),bars,days)
    def drow(icon,name,pct,detail,badge,ok=False):
        return ('<div class="row" style="height:32px;gap:12px">%s<span style="width:92px">%s</span><div class="bar%s" style="width:180px"><i style="width:%d%%"></i></div>'
                '<span class="mono small" style="width:40px;text-align:right">%d%%</span><span class="mono small t2">%s</span><span class="sp"></span>%s</div>')%(ic(icon,16,'c-t2'),name,' ok' if ok else '',pct,pct,detail,badge)
    graph=('<svg width="1118" height="52" viewBox="0 0 1118 52" preserveAspectRatio="none" style="margin-top:10px;width:100%">'
           '<path d="M0 40 L60 34 L120 36 L180 22 L240 26 L300 18 L360 24 L420 12 L480 20 L540 16 L600 28 L660 14 L720 18 L780 10 L840 22 L900 16 L960 24 L1020 12 L1080 18 L1118 14 L1118 52 L0 52 Z" fill="var(--accent-soft)" stroke="none"/>'
           '<path d="M0 40 L60 34 L120 36 L180 22 L240 26 L300 18 L360 24 L420 12 L480 20 L540 16 L600 28 L660 14 L720 18 L780 10 L840 22 L900 16 L960 24 L1020 12 L1080 18 L1118 14" fill="none" stroke="var(--accent)" stroke-width="1.5"/></svg>')
    run=('<div class="sech"><span class="h2">Running now</span><span class="pill">1</span><span class="sp"></span>%s</div>'
      '<div class="card" style="flex:none;border-color:var(--b-strong)">'
      '<div class="row">%s<span class="h2">Workspace</span>%s<span class="sp"></span>%s</div>'
      '<div class="small t3" style="margin:4px 0 10px">Started 4 minutes ago · triggered by schedule</div>'
      '<div class="bar h8"><i style="width:68%%"></i></div>'
      '<div class="mono small" style="margin-top:10px">250,800 of 360,000 files · 18 GB of 27 GB · 24 MB/s · about 3m 10s left</div>'
      '<div class="mono small t3" style="margin-top:2px">Scanning C:\\Users\\Andreas\\workspace\\superbackup\\crates\\app\\src\\gui\\theme.rs</div>'
      '%s<div class="hr" style="margin:10px 0 6px"></div>%s%s</div>')%(
        btn('Stop all',None,'dghost sm'),ic('refresh-cw',18,'c-acc'),bdg('info','Running'),btn('Stop','square','sm'),graph,
        drow('cloud','OneDrive',36,'45,600 / 120,000 files · 8.0 MB/s up',bdg('info','Running')),
        drow('database','StorJ',100,'120,000 / 120,000 files · finished 00:36',bdg('ok','Succeeded'),True))
    jobs=('<div class="sech"><span class="h2">Jobs</span><span class="pill">3</span><span class="sp"></span>%s</div>'
      '<div style="display:grid;grid-template-columns:1fr 1fr;gap:12px;flex:none">%s%s%s</div>')%(
        btn('New job…','plus','ghost sm'),
        job_card('Workspace',bdg('info','Running'),'C:\\Users\\Andreas\\workspace · daily at 00:30','<div class="bar" style="flex:1"><i style="width:68%"></i></div><span class="mono small t2" style="margin-left:6px">68%</span>','info'),
        job_card('Documents',bdg('ok','Succeeded'),'Last run 6 hours ago · next in 3 hours',chip('cloud','OneDrive')+chip('database','StorJ'),'ok'),
        job_card('Photos',bdg('warn','Warnings'),'Last run Sunday 03:30 · 2 files skipped',chip('database','StorJ'),'warn'))
    return window(panel(hdr,summ+run+jobs),'dashboard','Search jobs')

# ---------- 2 Jobs + detail ----------
def jobs():
    hdr=('<span class="h2">Jobs</span><span class="pill">5</span><span class="sp"></span>'
         '<span class="combo">Group by: none %s</span><span class="combo">All jobs %s</span>%s')%(ic('chevron-down',14),ic('chevron-down',14),btn('New job','plus','pri'))
    cols='grid-template-columns:20px minmax(0,2.1fr) 52px 76px minmax(0,1.1fr) 104px 64px'
    def tr(st,name,sub,fold,dest,sched,last,act,cls=''):
        nm='<div class="el"><span class="strong">%s</span>%s</div>'%(name,(' <span class="small t3" style="margin-left:8px">%s</span>'%sub) if sub else '')
        d=''.join(ic(i,16,'c-t2') for i in dest)
        return '<div class="tr %s" style="%s">%s%s<span class="num">%s</span><span class="row" style="gap:6px">%s</span><span class="t2 el">%s</span><span class="t2 small">%s</span><span class="small %s" style="text-align:right">%s</span></div>'%(cls,cols,st,nm,fold,d,sched,last,'t2' if act!='Stop' else 'c-bad',act)
    tbl=('<div class="tbl" style="flex:1;min-width:0;align-self:flex-start">'
      '<div class="tr th" style="%s"><span></span><span class="row" style="gap:4px;color:var(--t1)">Name %s</span><span style="text-align:right">Folders</span><span>Destinations</span><span>Schedule</span><span>Last run</span><span></span></div>'%(cols,ic('chevron-up',12))
      + tr(ic('refresh-cw',16,'c-acc'),'Workspace','Everything under the workspace folder',2,['cloud','database'],'Daily at 00:30','Running · 68%','Stop','sel')
      + tr(ic('circle-check',16,'c-ok'),'Documents','',2,['cloud','database'],'Daily at 04:30 and 18:00','6 hours ago','Run now')
      + tr(ic('triangle-alert',16,'c-warn'),'Photos','',1,['database'],'Sundays at 03:30','Sun 03:30','Run now','hov')
      + tr(ic('circle-check',16,'c-ok'),'Mail archive','',1,['cloud'],'Weekly, Mondays at 01:00','Mon 01:00','Run now')
      + tr(ic('pause',16,'c-t3'),'<span class="t2">Scratch VM</span>','Disabled',1,['hard-drive'],'Manual only','29 Nov 00:33','Run now')
      + '</div>')
    def kv(k,v): return '<span class="t3">%s</span><span>%s</span>'%(k,v)
    def rr(icon,cls,when,dur,size,note=''):
        return '<div class="row small" style="height:28px">%s<span style="width:100px;flex:none">%s</span><span class="mono t2" style="width:50px;flex:none;text-align:right">%s</span><span class="mono t2" style="width:54px;flex:none;text-align:right">%s</span><span class="t3" style="margin-left:6px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0">%s</span></div>'%(ic(icon,14,cls),when,dur,size,note)
    det=('<div style="width:388px;flex:none;border:1px solid var(--b-subtle);background:var(--surface);border-radius:10px;padding:16px;display:flex;flex-direction:column;gap:12px;align-self:stretch">'
      '<div class="row">%s<span class="h2">Workspace</span>%s<span class="sp"></span>%s</div>'
      '<div class="small t2" style="margin-top:-6px">Everything under the workspace folder</div>'
      '<div><div class="bar h8"><i style="width:68%%"></i></div><div class="mono small t2" style="margin-top:6px">18 GB of 27 GB · 24 MB/s · about 3m 10s left</div></div>'
      '<div class="row">%s%s%s</div><div class="hr"></div>'
      '<div class="kv" style="grid-template-columns:92px 1fr;gap:8px 12px">%s%s%s%s%s%s</div><div class="hr"></div>'
      '<div class="row"><span class="h3">Recent runs</span><span class="sp"></span><span class="small link">Open in Activity</span></div><div>%s%s%s%s%s</div>'
      '<span class="sp"></span><div class="row"><span class="small t3">Enter opens the full job page</span><span class="sp"></span>%s</div></div>')%(
        ic('repeat',18,'c-acc'),bdg('info','Running'),ib('x','sm'),
        btn('Stop','square','sm'),btn('Edit','pencil','sm'),btn('Preview','eye','ghost sm'),
        kv('Folders','<span class="mono small">C:\\Users\\Andreas\\workspace<br>C:\\Users\\Andreas\\.config</span>'),
        kv('Destinations','<span class="row" style="flex-wrap:wrap;gap:6px">%s%s</span>'%(chip('cloud','OneDrive'),chip('database','StorJ'))),
        kv('Schedule','Daily at 00:30'),kv('Next run','Tomorrow 00:30'),kv('Excludes','node_modules, target, .venv <span class="t3">+ 9 more</span>'),kv('Keeps','30 daily · 12 monthly'),
        rr('refresh-cw','c-acc','Today 00:30','4m','18 GB','running'),rr('circle-check','c-ok','Yesterday 00:30','6m 12s','1.4 GB'),
        rr('circle-check','c-ok','8 Dec 00:30','5m 48s','842 MB'),rr('octagon-x','c-bad','7 Dec 00:30','0m 41s','—','OneDrive unreachable'),rr('circle-check','c-ok','6 Dec 00:30','7m 02s','2.1 GB'),
        btn('Open job','arrow-right','ghost sm'))
    return window(panel(hdr,'<div class="row" style="gap:12px;align-items:stretch;flex:1;min-height:0">%s%s</div>'%(tbl,det)),'jobs','Search jobs')

# ---------- 3/4 Restore ----------
FCOLS='grid-template-columns:minmax(0,1fr) 76px 112px'
def fl(icon,name,size,date,cls='',chk=None):
    i=ic(icon,16,'i-folder' if icon.startswith('folder') else 'i-file')
    return '<div class="fl %s" style="%s"><span class="nm">%s<span class="el">%s</span></span><span class="num">%s</span><span class="dt">%s</span></div>'%(cls,FCOLS,i,name,size,date)
def flh():
    return '<div class="fl th" style="%s"><span class="row" style="gap:4px;color:var(--t1)">Name %s</span><span style="text-align:right">Size</span><span>Modified</span></div>'%(FCOLS,ic('chevron-up',12))
def left_pane(focus=True, dragging=False):
    rows=[('folder','dotfiles','—','08 Dec 22:14',''),('folder','infra','—','05 Dec 00:35',''),('folder','notes','—','09 Dec 19:02',''),
          ('folder','scripts','—','08 Dec 00:35',''),('folder','superbackup','—','09 Dec 23:51','sel'),('folder','website','—','09 Dec 22:35','sel'),
          ('file-text','README.md','4.7 kB','08 Dec 18:35',''),('file-code','backup-all.ps1','2.9 kB','06 Dec 00:35',''),('file-text','todo.txt','812 B','09 Dec 19:35','sel'),
          ('file','workspace.code-workspace','1.2 kB','07 Dec 00:35','')]
    body=flh()+'<div style="padding-top:4px">'+''.join(fl(*r) for r in rows)+'</div>'
    return ('<div class="fp%s">'
      '<div class="tb"><span class="combo" style="height:28px">%s OneDrive %s</span><span class="combo" style="height:28px;flex:1">%s Today 00:35 · Workspace%s</span><span class="ptag">%s Snapshot · read-only</span></div>'
      '<div class="tb">%s%s<div class="bc">%s C: %s Users %s Andreas %s <b>workspace</b></div>%s</div>'
      '<div class="lst">%s</div>'
      '<div class="st"><span>10 items</span><span>·</span><span style="color:var(--t1)">3 selected · 1.2 GB</span><span class="sp"></span><span>Snapshot 2 of 31</span></div></div>')%(
        ' focus' if focus else '',ic('cloud',14),ic('chevron-down',14),ic('history',14),ic('chevron-down',14),ic('lock',12),
        ib('arrow-left','sm'),ib('arrow-up','sm'),ic('hard-drive',14),ic('chevron-right',12),ic('chevron-right',12),ic('chevron-right',12),ib('refresh-cw','sm',14),body)
def right_pane(drop=False):
    rows=[('folder','2026-11-02','—','02 Nov 21:10',''),('folder','2026-11-29','—','29 Nov 09:44',''),('folder','old-laptop','—','14 Oct 18:20',''),
          ('file-text','restore-notes.txt','1.1 kB','29 Nov 09:50','')]
    body=flh()+'<div style="padding-top:4px">'+''.join(fl(*r) for r in rows)+'</div>'
    extra=''
    if drop:
        extra=('<div class="drop-hint">%s Drop to restore 3 items into D:\\Restore</div>'
               '<div class="ghost-drag" style="left:248px;top:306px">%s<span>superbackup, website, todo.txt</span><span class="n">3</span></div>'
               '<svg class="cursor" style="left:228px;top:286px" width="22" height="22" viewBox="0 0 24 24" fill="currentColor" stroke="var(--rail)" stroke-width="1.2" stroke-linejoin="round"><path d="M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z"/></svg>')%(ic('download',16),ic('files',18,'c-acc'))
    return ('<div class="fp%s">'
      '<div class="tb"><span class="ptag">%s This PC</span><span class="seg" style="height:28px"><span>C:</span><span class="sel">D:</span><span>E:</span></span><span class="sp"></span>%s</div>'
      '<div class="tb">%s%s<div class="bc">%s D: %s <b>Restore</b></div>%s</div>'
      '<div class="lst">%s</div>%s'
      '<div class="st"><span>4 items</span><span class="sp"></span><span>D: · 412 GB free of 1.8 TB</span></div></div>')%(
        ' drop' if drop else '',ic('monitor',12),btn('New folder','folder-plus','sm'),
        ib('arrow-left','sm'),ib('arrow-up','sm'),ic('hard-drive',14),ic('chevron-right',12),ib('refresh-cw','sm',14),body,extra)
def restore_hdr():
    return ('<span class="h2">Restore</span><span class="sp"></span><span class="row small t2" style="margin-right:8px"><i class="tog"></i>Show hidden files</span>'
            '%s')%(btn('Restore 3 items to D:\\Restore','arrow-right','pri',kbd='F5').replace('class="btn pri"','class="btn pri" style="padding-right:0"')[:-7]+'<span style="display:flex;align-items:center;justify-content:center;width:28px;height:28px;border-left:1px solid var(--fill-b);margin-left:6px">'+ic('chevron-down',14)+'</span></span>')
def restore_drag():
    return window(panel(restore_hdr(),'<div class="panes2">%s%s</div>'%(left_pane(True),right_pane(True))),'restore','Filter files in workspace')
def restore_confirm():
    def item(icon,name,detail,size):
        return '<div class="row" style="height:30px;gap:10px">%s<span>%s</span><span class="small t3">%s</span><span class="sp"></span><span class="mono small t2">%s</span></div>'%(ic(icon,16,'i-folder' if icon=='folder' else 'i-file'),name,detail,size)
    def opt(sel,title,desc):
        return '<div class="opt%s"><i class="rad%s" style="margin-top:2px"></i><div><b>%s</b><small>%s</small></div></div>'%(' sel' if sel else '',' on' if sel else '',title,desc)
    modal=('<div class="scrim"></div><div class="modal" style="width:620px;left:410px;top:132px">'
      '<div class="mh">%s<span class="h2">Restore 3 items</span><span class="sp"></span>%s</div><div class="mb">'
      '<div class="kv"><span>From</span><span>%s OneDrive · snapshot <b class="strong">Today 00:35</b> <span class="mono small t3">k9f2ab7c31de</span><br><span class="mono small t2">C:\\Users\\Andreas\\workspace</span></span>'
      '<span>To</span><span class="row"><span class="mono small" style="font-size:13px">D:\\Restore</span><span class="sp"></span><span class="small link">Change…</span></span></div>'
      '<div style="border:1px solid var(--b-subtle);border-radius:8px;padding:4px 12px;background:var(--canvas)">%s%s%s</div>'
      '<div class="small t2" style="margin-top:-6px">20,515 files · 1.2 GB to download · D: has 412 GB free</div>'
      '<div class="banner warn">%s<span>2 of these already exist in D:\\Restore: <b class="strong">todo.txt</b> and the folder <b class="strong">website</b> (14 files inside differ).</span></div>'
      '<div><div class="lbl">If a file already exists</div><div class="row" style="align-items:stretch">%s%s%s</div></div>'
      '<div class="row"><i class="chk on">%s</i><span>Restore modified times and permissions</span></div>'
      '</div><div class="mf"><span class="small t3">Nothing in the snapshot is changed by restoring.</span><span class="sp"></span>%s%s</div></div>')%(
        ic('history',22,'c-acc'),ib('x'),
        '<span style="display:inline-block;vertical-align:-3px;margin-right:2px;color:var(--t2)">%s</span>'%ic('cloud',15),
        item('folder','superbackup','18,204 files','1.1 GB'),item('folder','website','2,310 files','96 MB'),item('file-text','todo.txt','','812 B'),
        ic('triangle-alert',16),
        opt(True,'Skip','Keep what is on disk. Only missing files are written.'),opt(False,'Overwrite','Replace with the snapshot’s version.'),opt(False,'Keep both','Restored copy is named “name (restored)”.'),
        ic('check',12),btn('Cancel'),'<span class="btn pri foc">Restore 3 items</span>')
    return window(panel(restore_hdr(),'<div class="panes2">%s%s</div>'%(left_pane(True),right_pane(False))),'restore','Filter files in workspace',overlay=modal)
