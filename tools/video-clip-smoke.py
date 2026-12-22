"""Run a staged Release with no PATH decoder. Generate and inspect media externally."""
import argparse
import array
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


def verify(app, folder, ext, codec, sound):
    source = folder / ('广告.' + ext)
    run = subprocess.check_output
    run(['ffmpeg','-v','error','-f','lavfi','-i',
         'color=red:s=160x90:r=30:d=1[r];color=blue:s=160x90:r=30:d=1[b];[r][b]concat=n=2:v=1:a=0,drawbox=x=0:y=0:w=80:h=90:color=green:t=fill',
         '-f','lavfi','-i','sine=frequency=440:sample_rate=48000:duration=2',
         '-c:v',codec,'-pix_fmt','yuv420p','-c:a',sound,source])
    camera = dict(x=3360,y=1400,width=1456,height=819,zoom=1)
    clip = dict(sourceInMs=1100,sourceOutMs=1900,playbackRate=2,startMs=0,endMode='hide',
                audioEnabled=True,volume=1,crop=dict(left=0.5))
    obj = dict(id='ad',refId='src',type='prop',x=3360,y=1400,width=1456,height=819,
               videoClip=clip,scaleX=1,scaleY=1,visible=True,spawned=True,alpha=1)
    def scene(key, ad=False):
        return dict(id=key,aaVideoInsert=ad,setup=dict(camera=camera,objects=[obj] if ad else []),
                    script=[] if ad else [dict(type='action',id=key+'-action',duration=400,actions=[])])
    data=dict(meta=dict(version='2.0.0',fps=25,resolution=dict(w=320,h=180)),
              assets=dict(props=[dict(id='src',type='video',url=source.name,durationMs=2000)]),
              episodes=[dict(id='ep',scenes=[scene('before'),scene('ad',True),scene('after')])])
    project = folder / 'insert.anime'
    project.write_text(json.dumps(data),encoding='utf8')
    result = folder / (ext + '-result.mp4')
    run([app,'export',project,result,'1','cpu'],env=dict(os.environ,PATH='',LOCALAPPDATA=str(folder)),timeout=90)
    video = run(['ffmpeg','-v','error','-i',result,'-an','-pix_fmt','rgb24','-f','rawvideo','-'])
    assert len(video)==320*180*3*30,len(video)
    for i in range(30):
        for x in (30,280):
            start = ((i*180+90)*320+x)*3
            r,g,b=video[start:start+3]
            assert (b>170 and r<80 and g<80)==(10<=i<20),(i,x,r,g,b)
    samples = array.array('f',run(['ffmpeg','-v','error','-i',result,'-vn','-ac','1','-ar','48000','-f','f32le','-']))
    peaks=[max(map(abs,samples[i*19200+2000:(i+1)*19200-2000])) for i in range(3)]
    assert peaks[0]<0.001 and peaks[1]>0.03 and peaks[2]<0.001,peaks
    print(ext, '30 frames, ad frames 10..19, audio peaks:',peaks)

    if ext != 'mp4':
        return
    # 2x source spans the red/blue boundary at local 200 ms. Freeze red
    # through 320 ms, then resume at the original clock. No audio overlap.
    clip.update(sourceInMs=600,sourceOutMs=1400)
    obj.update(aaVideoFreeze=dict(sourceMs=760,durationMs=240),aaPreservePitch=True)
    data['episodes'][0]['scenes'][1]['aaTransition']=dict(type='fadeIn',durationMs=120)
    project.write_text(json.dumps(data),encoding='utf8')
    result=folder/'freeze.mp4'
    run([app,'export',project,result,'1','cpu'],env=dict(os.environ,PATH='',LOCALAPPDATA=str(folder)),timeout=90)
    video=run(['ffmpeg','-v','error','-i',result,'-an','-pix_fmt','rgb24','-f','rawvideo','-'])
    assert len(video)==320*180*3*30
    def pixel(frame):
        offset=((frame*180+90)*320+160)*3
        return tuple(video[offset:offset+3])
    colors=[pixel(i) for i in range(10,20)]
    assert pixel(10)[0]<40 and pixel(13)[0]>180,colors
    assert pixel(16)[0]>180 and pixel(19)[2]>180,colors
    audio=array.array('f',run(['ffmpeg','-v','error','-i',result,'-vn','-ac','1','-ar','48000','-f','f32le','-']))
    body=audio[24000:33600]
    hz=sum(a<=0<b for a,b in zip(body,body[1:]))*5
    assert 425<=hz<=455,hz
    print('fade, timed freeze, resume, pitch:', colors, hz, 'Hz')

    # Verify actual reverse playback before and after GPU grading, not just the clock.
    del obj['aaVideoFreeze']
    data['episodes'][0]['scenes'][1].pop('aaTransition')
    clip.update(reverse=True, crop={})
    for keyed in (False, True):
        if keyed:
            obj.update(aaColorGrade=dict(saturation=0), aaChromaKey=dict(screen='green',threshold=0.12,softness=0.04))
        project.write_text(json.dumps(data), encoding='utf8')
        result=folder/f'reverse-{keyed}.mp4'
        run([app,'export',project,result,'1','cpu'], env=dict(os.environ,PATH='',LOCALAPPDATA=str(folder)), timeout=90)
        video=run(['ffmpeg','-v','error','-i',result,'-an','-pix_fmt','rgb24','-f','rawvideo','-'])
        def sample(frame,x):
            offset=((frame*180+90)*320+x)*3
            return tuple(video[offset:offset+3])
        early,late=sample(11,240),sample(18,240)
        if keyed:
            assert max(early)-min(early)<8 and max(late)-min(late)<8 and late[0]>early[0]+25,(early,late)
            assert all(abs(a-b)<8 for a,b in zip(sample(11,50),sample(2,50))), (sample(11,50),sample(2,50))
        else:
            assert early[2]>180 and late[0]>180 and sample(11,50)[1]>90,(early,late)
        print('reverse, key + grade:',keyed,early,late)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--release',type=Path,default=Path('target/release'))
    parser.add_argument('--encoder',type=Path,default=Path('packaging/windows/ffmpeg/ffmpeg.exe'))
    args=parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        folder=Path(tmp)
        for name in ['animation-agent.exe','aa_audio.dll','aa_import.dll','aa_project.dll','aa_typography.dll','aa_agent.dll']:
            shutil.copy2(args.release/name,folder/name)
        (folder/'tools').mkdir()
        shutil.copy2(args.encoder,folder/'tools/ffmpeg.exe')
        for spec in [('mp4','libx264','aac'),('webm','libvpx-vp9','libopus')]:
            verify(folder/'animation-agent.exe',folder,*spec)
