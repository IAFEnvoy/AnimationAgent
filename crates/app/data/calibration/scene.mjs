import {stripTypeScriptTypes} from 'node:module';
import {readFileSync,writeFileSync,mkdtempSync,copyFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {execFileSync} from 'node:child_process';

const [root,pixi,edge] = process.argv.slice(2);
const dir=mkdtempSync(join(tmpdir(),'aa-reference-'));
const src=readFileSync(join(root,'src/core/animation/DynamicEffectManager.ts'),'utf8');
const js=stripTypeScriptTypes(src).replaceAll('export ','');
copyFileSync(pixi,join(dir,'pixi.js'));
function render(){
    if(PIXI.VERSION!=='7.4.3') throw Error(PIXI.VERSION);
    const renderer=new PIXI.Renderer({width:128,height:80,preserveDrawingBuffer:true,antialias:false});
    const sheet=document.createElement('canvas');
    sheet.width=128;
    sheet.height=400;
    for(let i=0;i<=4;i++){
        const stage=new PIXI.Container();
        stage.position.set(-6,-4);
        const effect=type=>DynamicEffectManager.calculateWithProgress({type},i/4,1500);
        function box(parent,x,y,w,h,tint,alpha=1){
            const s=new PIXI.Sprite(PIXI.Texture.WHITE);
            s.anchor.set(.5);
            s.position.set(x,y);
            s.width=w;
            s.height=h;
            s.tint=tint;
            s.alpha=alpha;
            parent.addChild(s);
            return s;
        }
        box(stage,70,44,128,80,0x172342);
        box(stage,70,68,128,32,0x286764);
        const g=stage.addChild(new PIXI.Container());
        g.position.set(68,41);
        g.rotation=.19;
        const breathe=effect('breathe');
        g.scale.set(1+breathe.deltaScaleX,1+breathe.deltaScaleY);
        box(g,-9,1,58,31,0x628aff,.75);
        const f=effect('float');
        box(g,10+f.deltaX,2+f.deltaY,52,26,0xffb546,.8*effect('shatter').shatterAlpha);
        box(g,19,-6,13,22,0xff6379,.6);
        const bar=box(stage,70,60,116,6,0x92fdf2,.7);
        const mask=new PIXI.Graphics().beginFill(0xffffff).drawRect(27,54,83,12).endFill();
        stage.addChild(mask);
        bar.mask=mask;
        renderer.render(stage);
        sheet.getContext('2d').drawImage(renderer.view,0,i*80);
    }
    document.body.textContent=sheet.toDataURL();
}
const page=join(dir,'index.html');
writeFileSync(page,'<body><script src="pixi.js"></script><script>'+js+'\n('+render.toString()+')()</script></body>');
const dom=execFileSync(edge,['--headless=new','--no-first-run','--user-data-dir='+join(dir,'profile'),'--dump-dom',pathToFileURL(page).href],{encoding:'utf8',timeout:30000,stdio:['ignore','pipe','ignore']});
const data=dom.match(/<body>data:image\/png;base64,([^<]+)/);
if(!data) throw Error(dom.slice(0,250));
writeFileSync(new URL('scene.png',import.meta.url),Buffer.from(data[1],'base64'));
