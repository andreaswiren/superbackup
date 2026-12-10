"""Seed -> token derivation for the superbackup redesign. Reference implementation of SPEC.md section 4."""
import json, sys

def h2r(h): h=h.lstrip('#'); return tuple(int(h[i:i+2],16) for i in (0,2,4))
def r2h(c): return '#%02X%02X%02X' % tuple(int(round(x)) for x in c)
def mix(a,b,t):
    a,b=h2r(a),h2r(b); return r2h(tuple(round(x+(y-x)*t) for x,y in zip(a,b)))
def lum(h):
    def ch(v):
        s=v/255
        return s/12.92 if s<=0.03928 else ((s+0.055)/1.055)**2.4
    r,g,b=h2r(h); return 0.2126*ch(r)+0.7152*ch(g)+0.0722*ch(b)
def cr(a,b):
    la,lb=lum(a),lum(b); hi,lo=max(la,lb),min(la,lb); return (hi+0.05)/(lo+0.05)
K='#000000'; W='#FFFFFF'; INK='#111111'

def push(color, toward, bgs, target, step=0.04):
    """Move `color` toward `toward` in `step` increments until contrast >= target on every bg."""
    c=color; t=0.0
    while min(cr(c,b) for b in bgs) < target and t < 1.0:
        t=min(1.0,t+step); c=mix(color,toward,t)
    return c

import colorsys
def push_l(color, toward, bgs, target, step=0.02):
    """Chromatic nudge: keep hue and saturation, step HSL lightness toward the lightness of `toward`."""
    r,g,b=[x/255 for x in h2r(color)]; h,l,s=colorsys.rgb_to_hls(r,g,b)
    tl=colorsys.rgb_to_hls(*[x/255 for x in h2r(toward)])[1]
    d=step if tl>l else -step; c=color
    while min(cr(c,x) for x in bgs) < target and 0.0 < l < 1.0:
        l=min(1.0,max(0.0,l+d)); c=r2h(tuple(v*255 for v in colorsys.hls_to_rgb(h,l,s)))
    return c

SEEDS=['shell','canvas','surface','raised','border','text','text_muted','accent','success','warning','danger','info']

def derive(s, dark, accent_override=None, hc=False):
    T={}
    text=s['text']; D=dark
    body=7.0 if hc else 4.5; ui=4.5 if hc else 3.0
    T['bg_canvas']=s['canvas']; T['bg_rail']=s['shell']; T['bg_surface']=s['surface']
    T['bg_surface_hover']=mix(s['surface'],text,0.05)
    T['bg_raised']=s['raised']
    T['bg_input']=mix(s['canvas'],K,0.30) if D else mix(s['surface'],W,0.50)
    T['bg_code']=mix(s['canvas'],K,0.18) if D else mix(s['canvas'],text,0.03)
    T['bg_scrim']=(K,0.62) if D else (text,0.42)
    surfaces=[T['bg_rail'],T['bg_canvas'],T['bg_surface'],T['bg_raised']]
    # text
    T['text_primary']=text
    T['text_muted']=push(s['text_muted'],text,surfaces,body,0.03)
    T['text_secondary']=mix(T['text_muted'],text,0.45)
    T['text_disabled']=mix(T['text_muted'],s['raised'],0.55)
    # lines
    T['border_subtle']=s['border']
    T['border_strong']=mix(s['border'],text,0.14)
    T['border_control']=push(mix(s['border'],text,0.30),text,[T['bg_surface'],T['bg_raised'],T['bg_input'],T['bg_canvas']],ui,0.02)
    # accent
    a0=accent_override or s['accent']
    acc=push_l(a0,text,[T['bg_canvas'],T['bg_surface'],T['bg_raised']],body)
    T['accent']=acc
    T['text_link']=acc
    T['border_focus']=push_l(acc,text,[T['bg_rail'],T['bg_canvas'],T['bg_surface'],T['bg_raised']],ui)
    on = W if cr(W,acc)>=cr(INK,acc) else INK
    away = K if on==W else W
    fill=acc; t=0.0
    def variants(f):
        # rest, hover, active. Dark ink label: hover lighter, pressed darker. White label: hover darker, pressed darker still.
        return (f, mix(f,W,0.10), mix(f,INK,0.08)) if on==INK else (f, mix(f,K,0.10), mix(f,K,0.18))
    while min(cr(on,v) for v in variants(fill)) < body and t<1.0:
        t+=0.04; fill=mix(acc,away,t)
    T['text_oncolor']=on
    T['accent_fill'],T['accent_fill_hover'],T['accent_fill_active']=variants(fill)
    T['accent_fill_border']=mix(fill,W if D else K,0.22)
    T['bg_selected']=mix(s['surface'],acc,0.20 if D else 0.16)
    # status
    for name in ['success','warning','danger','info']:
        seed=s[name]
        mark=push_l(seed,text,[T['bg_canvas'],T['bg_surface'],T['bg_raised'],T['bg_rail']],ui)
        tint_bg=mix(s['surface'],seed,0.18 if D else 0.13)
        tint_text=push(mix(seed,text,0.30 if D else 0.45),text,[tint_bg],body,0.05)
        T[name]={'mark':mark,'tint_bg':tint_bg,'tint_text':tint_text}
    T['neutral']={'mark':T['text_muted'],'tint_bg':T['bg_raised'],'tint_text':T['text_secondary']}
    # danger fills
    df=mix(s['danger'],K,0.38 if D else 0.20); t=0.38 if D else 0.20
    def dv(f): return f, mix(f,W,0.10), mix(f,K,0.12)
    while min(cr(W,v) for v in dv(df)) < body and t<1.0:
        t+=0.04; df=mix(s['danger'],K,t)
    T['danger_fill'],T['danger_fill_hover'],T['danger_fill_active']=dv(df)
    T['danger_fill_border']=push(mix(df,W,0.30) if D else mix(df,K,0.12),W if D else K,[T['bg_surface']],3.0,0.05)
    # misc
    T['progress_track']=mix(s['surface'],text,0.13)
    T['progress_fill']=push_l(acc,text,[T['progress_track']],3.0)
    T['progress_fill_warn']=T['warning']['mark']; T['progress_fill_error']=T['danger']['mark']
    T['rail_selected_bg']=mix(s['shell'],text,0.10 if D else 0.08)
    T['rail_selected_marker']=acc
    T['overlay_locked']=(s['canvas'],0.70 if D else 0.72)
    # terminal ANSI (8 normal; bright = mix toward text 25%)
    blue='#6F9FE8' if D else '#2F5FB8'; mag='#C58BE0' if D else '#8B3FB0'
    T['ansi']=[T['bg_code'] if D else text, T['danger']['mark'],T['success']['mark'],T['warning']['mark'],
               push_l(blue,text,[T['bg_code']],4.5),push_l(mag,text,[T['bg_code']],4.5),T['info']['mark'],T['text_secondary'] if D else T['text_muted']]
    return T

def check(T, hc=False):
    """Return list of (label, ratio, threshold, ok)."""
    out=[]
    body=7.0 if hc else 4.5; ui=4.5 if hc else 3.0
    def add(l,a,b,th): r=cr(a,b); out.append((l,r,th,r>=th-1e-9))
    for bgn in ['bg_rail','bg_canvas','bg_surface','bg_raised']:
        for tn in ['text_primary','text_secondary','text_muted']:
            add(f'{tn} on {bgn}',T[tn],T[bgn],body)
    add('text_primary on bg_selected',T['text_primary'],T['bg_selected'],body)
    add('text_primary on rail_selected_bg',T['text_primary'],T['rail_selected_bg'],body)
    add('text_secondary on rail_selected_bg',T['text_secondary'],T['rail_selected_bg'],4.5)
    add('text_primary on bg_input',T['text_primary'],T['bg_input'],body)
    add('text_muted on bg_input',T['text_muted'],T['bg_input'],4.5)
    add('text_primary on bg_code',T['text_primary'],T['bg_code'],body)
    add('text_primary on bg_surface_hover',T['text_primary'],T['bg_surface_hover'],body)
    add('text_muted on bg_surface_hover',T['text_muted'],T['bg_surface_hover'],4.5)
    for bgn in ['bg_surface','bg_raised','bg_input','bg_canvas']:
        add(f'border_control on {bgn}',T['border_control'],T[bgn],ui)
    for bgn in ['bg_rail','bg_canvas','bg_surface']:
        add(f'border_focus on {bgn}',T['border_focus'],T[bgn],ui)
    for bgn in ['bg_canvas','bg_surface','bg_raised']:
        add(f'accent on {bgn}',T['accent'],T[bgn],body)
    add('accent (marker) on bg_rail',T['accent'],T['bg_rail'],3.0)
    for v in ['accent_fill','accent_fill_hover','accent_fill_active']:
        add(f'text_oncolor on {v}',T['text_oncolor'],T[v],body)
    add('accent_fill on bg_surface (button boundary)',T['accent_fill'],T['bg_surface'],3.0)
    for v in ['danger_fill','danger_fill_hover','danger_fill_active']:
        add(f'white on {v}',W,T[v],body)
    for n in ['success','warning','danger','info','neutral']:
        add(f'{n}.tint_text on tint_bg',T[n]['tint_text'],T[n]['tint_bg'],body)
        add(f'{n}.mark on bg_surface',T[n]['mark'],T['bg_surface'],ui)
        add(f'{n}.mark on bg_rail',T[n]['mark'],T['bg_rail'],3.0)
    add('progress_fill on progress_track',T['progress_fill'],T['progress_track'],3.0)
    for i,c in enumerate(T['ansi'][1:],1):
        add(f'ansi[{i}] on bg_code',c,T['bg_code'],4.5)
    dis=cr(T['text_disabled'],T['bg_raised']); out.append(('text_disabled on bg_raised (must be < 4.5)',dis,4.5,dis<4.5 or hc))
    return out

THEMES=json.load(open('seeds.json'))
if __name__=='__main__':
    bad=0
    for th in THEMES['themes']:
        T=derive(th['seeds'],th['dark'],hc=th.get('high_contrast',False))
        res=check(T,th.get('high_contrast',False))
        fails=[r for r in res if not r[3]]
        mins={}
        print(f"== {th['id']:9s} dark={th['dark']} fails={len(fails)}  muted->{T['text_muted']} (seed {th['seeds']['text_muted']}) accent->{T['accent']} (seed {th['seeds']['accent']}) fill={T['accent_fill']} on={T['text_oncolor']} bctl={T['border_control']}")
        for f in fails: print('   FAIL %-45s %.2f < %.1f'%f[:3]); bad+=1
        # accent override sweep
        for a in THEMES['accents']:
            T2=derive(th['seeds'],th['dark'],accent_override=a['dark' if th['dark'] else 'light'],hc=th.get('high_contrast',False))
            f2=[r for r in check(T2,th.get('high_contrast',False)) if not r[3]]
            if f2: print('   accent',a['id'],'fails',[(x[0],round(x[1],2)) for x in f2]); bad+=1
    print('TOTAL PROBLEMS',bad)
