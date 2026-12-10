from derive import derive, mix, THEMES, cr
def css_vars(T, dark):
    v={
     'canvas':T['bg_canvas'],'rail':T['bg_rail'],'surface':T['bg_surface'],'surface-h':T['bg_surface_hover'],'raised':T['bg_raised'],
     'raised-h':mix(T['bg_raised'],T['text_primary'],0.08),'input':T['bg_input'],'code':T['bg_code'],'selected':T['bg_selected'],
     'b-subtle':T['border_subtle'],'b-strong':T['border_strong'],'b-control':T['border_control'],'focus':T['border_focus'],
     't1':T['text_primary'],'t2':T['text_secondary'],'t3':T['text_muted'],'t-dis':T['text_disabled'],'on':T['text_oncolor'],
     'accent':T['accent'],'fill':T['accent_fill'],'fill-h':T['accent_fill_hover'],'fill-b':T['accent_fill_border'],
     'ok':T['success']['mark'],'ok-bg':T['success']['tint_bg'],'ok-t':T['success']['tint_text'],
     'warn':T['warning']['mark'],'warn-bg':T['warning']['tint_bg'],'warn-t':T['warning']['tint_text'],
     'bad':T['danger']['mark'],'bad-bg':T['danger']['tint_bg'],'bad-t':T['danger']['tint_text'],
     'info':T['info']['mark'],'info-bg':T['info']['tint_bg'],'info-t':T['info']['tint_text'],
     'dfill':T['danger_fill'],'dfill-b':T['danger_fill_border'],
     'track':T['progress_track'],'prog':T['progress_fill'],'rail-sel':T['rail_selected_bg'],
     'drop':mix(T['bg_canvas'],T['accent'],0.10),'accent-soft':mix(T['bg_surface'],T['accent'],0.14),
     'a-blue':T['ansi'][4],'a-mag':T['ansi'][5],
     'scrim':'rgba(0,0,0,.62)' if dark else 'rgba(20,20,20,.42)',
     'shadow':'rgba(0,0,0,.5)' if dark else 'rgba(20,20,20,.18)',
    }
    return ';'.join('--%s:%s'%(k,val) for k,val in v.items())
CUSTOM={"shell":"#181614","canvas":"#201E1B","surface":"#292623","raised":"#33302C","border":"#3E3A35","text":"#EFEAE4","text_muted":"#A39C93","accent":"#D9B24C","success":"#6FBF73","warning":"#E8A23D","danger":"#F26D6D","info":"#56B9B0"}
def all_theme_css():
    out=[]
    for th in THEMES['themes']:
        T=derive(th['seeds'],th['dark'],hc=th.get('high_contrast',False))
        out.append('#sw-%s:checked~.gallery,.t-%s{%s}'%(th['id'],th['id'],css_vars(T,th['dark'])))
    out.append('.t-custom{%s}'%css_vars(derive(CUSTOM,True),True))
    return '\n'.join(out)
