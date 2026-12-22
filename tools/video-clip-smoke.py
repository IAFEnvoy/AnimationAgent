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
