//! Original distance-sampled brush engine. Sparse coverage tiles avoid canvas-sized scratch images.
//! Coverage is accumulated once per stroke, so opacity/blending does not depend on event batching.
use crate::{document::{self, LayerBlend}, raster::{self, Col}, tools::{BrushFill, ToolSettings}};
use egui::Pos2;
use std::collections::BTreeMap;
use tiny_skia::{Mask, Pixmap};

const TILE: usize = 128;
type Bounds = [i32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub width: f32,
    pub hardness: f32,
    pub spacing: f32,
    pub antialias: bool,
    pub smoothing: bool,
    pub blend: LayerBlend,
    pub overwrite: bool,
    pub fill: BrushFill,
    pub selection_antialias: bool,
}
impl Options {
    pub fn from_settings(s: &ToolSettings) -> Self {
        Self { width:s.brush_width, hardness:s.brush_hardness, spacing:s.brush_spacing,
            antialias:s.antialias, smoothing:s.brush_smoothing, blend:s.brush_blend,
            overwrite:s.overwrite, fill:s.brush_fill, selection_antialias:s.selection_antialias }.sanitized()
    }
    fn sanitized(mut self) -> Self {
        let valid=|v:f32,default:f32,lo:f32,hi:f32|if v.is_finite(){v.clamp(lo,hi)}else{default};
        self.width=valid(self.width,2.0,1.0,2000.0);
        self.hardness=valid(self.hardness,75.0,0.0,100.0);
        self.spacing=valid(self.spacing,15.0,1.0,1000.0);
        self
    }
}

/// One compact preference entry, with stable enum IDs rather than display names.
pub fn encode_settings(s: &ToolSettings) -> String {
    let o = Options::from_settings(s);
    serde_json::json!({
        "width": o.width, "hardness": o.hardness, "spacing": o.spacing,
        "antialias": o.antialias, "smoothing": o.smoothing,
        "blend": o.blend.id(), "overwrite": o.overwrite, "fill": o.fill.id(),
        "selection_antialias": o.selection_antialias
    }).to_string()
}

/// Missing or malformed entries retain defaults; numeric ranges are bounded.
pub fn restore_settings(s: &mut ToolSettings, text: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return };
    for (key, target, low, high) in [
        ("width", &mut s.brush_width, 1.0, 2000.0),
        ("hardness", &mut s.brush_hardness, 0.0, 100.0),
        ("spacing", &mut s.brush_spacing, 1.0, 1000.0),
    ] {
        if let Some(n) = v.get(key).and_then(|x| x.as_f64()) {
            if n.is_finite() { *target = n.clamp(low, high) as f32; }
        }
    }
    for (key, target) in [
        ("antialias", &mut s.antialias), ("smoothing", &mut s.brush_smoothing),
        ("overwrite", &mut s.overwrite), ("selection_antialias", &mut s.selection_antialias),
    ] {
        if let Some(b) = v.get(key).and_then(|x| x.as_bool()) { *target = b; }
    }
    if let Some(id) = v.get("blend").and_then(|x| x.as_u64()).and_then(|x| u8::try_from(x).ok()) {
        s.brush_blend = LayerBlend::from_id(id);
    }
    if let Some(id) = v.get("fill").and_then(|x| x.as_u64()).and_then(|x| u8::try_from(x).ok()) {
        s.brush_fill = BrushFill::from_id(id);
    }
}

struct Tile { coverage: Box<[u8; TILE*TILE]>, dirty: bool }
impl Tile { fn new()->Self { Self { coverage:Box::new([0;TILE*TILE]), dirty:false } } }

pub struct BrushStroke {
    options: Options,
    color: Col,
    other: Col,
    erase: bool,
    tiles: BTreeMap<(u32,u32),Tile>,
    processed: usize,
    raw: Option<Pos2>,
    filtered: Option<Pos2>,
    path: Option<Pos2>,
    input_remainder: f64,
    stamp_remainder: f64,
    bounds: Option<Bounds>,
    changed: Option<Bounds>,
    finished: bool,
}
fn union(a:Option<Bounds>, b:Bounds)->Option<Bounds> {
    Some(if let Some(a)=a { [a[0].min(b[0]),a[1].min(b[1]),a[2].max(b[2]),a[3].max(b[3])] } else { b })
}
fn restore(dst:&mut Pixmap,base:&Pixmap,r:Bounds) {
    let w=dst.width() as usize;
    for y in r[1].max(0) as usize..r[3].min(dst.height() as i32) as usize {
        let a=(y*w+r[0].max(0) as usize)*4;
        let b=(y*w+r[2].min(dst.width() as i32) as usize)*4;
        dst.data_mut()[a..b].copy_from_slice(&base.data()[a..b]);
    }
}
impl BrushStroke {
    pub fn new(options:Options,color:Col,other:Col,erase:bool)->Self {
        Self { options:options.sanitized(),color,other,erase,tiles:BTreeMap::new(),processed:0,
            raw:None,filtered:None,path:None,input_remainder:0.0,stamp_remainder:0.0,
            bounds:None,changed:None,finished:false }
    }
    /// Append only new input points. Changing settings rebuilds the coverage once, from the same base.
    pub fn render(&mut self,dst:&mut Pixmap,base:&Pixmap,selection:Option<&Mask>,points:&[Pos2],options:Options,finish:bool)->Option<Bounds> {
        let options=options.sanitized();
        if options!=self.options || points.len()<self.processed || (self.finished && points.len()>self.processed) {
            if let Some(r)=self.bounds { restore(dst,base,r); self.changed=Some(r); }
            let changed=self.changed;
            *self=Self::new(options,self.color,self.other,self.erase);
            self.changed=changed;
        }
        let (w,h)=(dst.width(),dst.height());
        for &p in &points[self.processed..] {
            if p.x.is_finite() && p.y.is_finite() { self.feed(p,w,h); }
        }
        self.processed=points.len();
        if finish && !self.finished {
            // Flush the smoothing tail to the real release point without changing stamp phase.
            if let Some(p)=self.raw { self.path_to(p,w,h); }
            self.finished=true;
        }
        self.composite(dst,base,selection);
        let changed=self.changed.take();
        if let Some(r)=changed { self.bounds=union(self.bounds,r); }
        changed
    }
    fn feed(&mut self,p:Pos2,w:u32,h:u32) {
        let Some(from)=self.raw else {
            self.raw=Some(p);self.filtered=Some(p);self.path=Some(p);self.stamp(p,w,h);return;
        };
        let delta=p-from;
        let length=delta.length() as f64;
        if !length.is_finite() { return; }
        if !self.options.smoothing { self.path_to(p,w,h); self.raw=Some(p); return; }
        if length>0.000001 {
            // Smooth on a fixed one-image-pixel input grid, not once per OS mouse event.
            let mut distance=1.0-self.input_remainder;
            while distance<=length+1e-7 {
                let sample=from+delta*(distance/length) as f32;
                let filtered=self.filtered.unwrap_or(from);
                let next=filtered+(sample-filtered)*0.45;
                self.filtered=Some(next);
                self.path_to(next,w,h);
                distance+=1.0;
            }
            self.input_remainder=(self.input_remainder+length)%1.0;
        }
        self.raw=Some(p);
    }
    fn path_to(&mut self,p:Pos2,w:u32,h:u32) {
        let Some(from)=self.path else {self.path=Some(p);self.stamp(p,w,h);return;};
        let delta=p-from;
        let length=delta.length() as f64;
        if length<1e-7 {self.path=Some(p);return;}
        let step=(self.options.width as f64*self.options.spacing as f64/100.0).max(0.05);
        let next=step-self.stamp_remainder;
        // Skip invisible stamp centres mathematically, while preserving the distance/phase.
        let radius=self.options.width/2.0+1.0;
        if let Some((lo,hi))=clip_segment(from,p,[-radius,-radius,w as f32+radius,h as f32+radius]) {
            let first=((lo as f64*length-next)/step).ceil().max(0.0) as u64;
            let last=((hi as f64*length-next)/step+1e-7).floor();
            if last>=first as f64 {
                for i in first..=last as u64 {
                    let distance=next+i as f64*step;
                    if distance<=length+1e-6 {self.stamp(from+delta*(distance/length) as f32,w,h);}
                }
            }
        }
        self.stamp_remainder=(self.stamp_remainder+length)%step;
        if step-self.stamp_remainder<1e-6 {self.stamp_remainder=0.0;}
        self.path=Some(p);
    }
    fn stamp(&mut self,p:Pos2,w:u32,h:u32) {
        let radius=self.options.width/2.0;
        let outer=radius+if self.options.antialias {0.5}else{0.0};
        let inner=if self.options.antialias { (radius*self.options.hardness/100.0).min((radius-0.5).max(0.0)) }else{radius};
        let (inner2,outer2)=(inner*inner,outer*outer);
        let x0=((p.x-outer).floor() as i32).clamp(0,w as i32);
        let x1=((p.x+outer).ceil() as i32).clamp(0,w as i32);
        let y0=((p.y-outer).floor() as i32).clamp(0,h as i32);
        let y1=((p.y+outer).ceil() as i32).clamp(0,h as i32);
        for y in y0..y1 {
            let dy=y as f32+0.5-p.y;
            let mut x=x0;
            while x<x1 {
                let tx=x as u32/TILE as u32;
                let ty=y as u32/TILE as u32;
                let end=x1.min((tx as i32+1)*TILE as i32);
                let tile=self.tiles.entry((tx,ty)).or_insert_with(Tile::new);
                let row=(y as usize%TILE)*TILE;
                for xx in x..end {
                    let index=row+xx as usize%TILE;
                    if tile.coverage[index]==255 {continue;}
                    let dx=xx as f32+0.5-p.x;
                    let d2=dx*dx+dy*dy;
                    if d2>outer2 {continue;}
                    let coverage=if !self.options.antialias || d2<=inner2 {255} else {
                        let t=((d2-inner2)/(outer2-inner2).max(1e-8)).clamp(0.0,1.0);
                        ((1.0-t*t*(3.0-2.0*t))*255.0+0.5) as u8
                    };
                    if coverage>tile.coverage[index] {
                        tile.coverage[index]=coverage;tile.dirty=true;
                        self.changed=union(self.changed,[xx,y,xx+1,y+1]);
                    }
                }
                x=end;
            }
        }
    }
    fn composite(&mut self,dst:&mut Pixmap,base:&Pixmap,selection:Option<&Mask>) {
        let w=dst.width() as usize;
        let h=dst.height() as usize;
        for (&(tx,ty),tile) in &mut self.tiles {
            if !tile.dirty {continue;}
            tile.dirty=false;
            let (x0,y0)=(tx as usize*TILE,ty as usize*TILE);
            let (tw,th)=(TILE.min(w-x0),TILE.min(h-y0));
            let general=!self.erase && !self.options.overwrite && self.options.blend!=LayerBlend::Normal;
            let mut source=general.then(||raster::new_pixmap(tw as u32,th as u32));
            let mut below=general.then(||raster::new_pixmap(tw as u32,th as u32));
            for y in 0..th { for x in 0..tw {
                let index=(y0+y)*w+x0+x;
                let j=index*4;
                let mut coverage=tile.coverage[y*TILE+x];
                if let Some(mask)=selection {
                    let m=mask.data()[index];
                    coverage=raster::mul8(coverage as u32,if self.options.selection_antialias {m as u32}else{if m>=128 {255}else{0}});
                }
                let color=if self.options.fill.secondary_at((x0+x) as i32,(y0+y) as i32) {self.other}else{self.color};
                let original=&base.data()[j..j+4];
                if general {
                    let a=raster::mul8(color.a as u32,coverage as u32);
                    let c=Col::rgba(color.r,color.g,color.b,a).premul();
                    let k=(y*tw+x)*4;
                    source.as_mut().unwrap().data_mut()[k..k+4].copy_from_slice(&c);
                    below.as_mut().unwrap().data_mut()[k..k+4].copy_from_slice(original);
                }else{
                    let target=&mut dst.data_mut()[j..j+4];
                    if self.erase {
                        for k in 0..4 {target[k]=raster::mul8(original[k] as u32,255-coverage as u32);}
                    }else if self.options.overwrite {
                        let c=color.premul();
                        for k in 0..4 {target[k]=((original[k] as u32*(255-coverage as u32)+c[k] as u32*coverage as u32+127)/255) as u8;}
                    }else{
                        let a=raster::mul8(color.a as u32,coverage as u32);
                        let c=Col::rgba(color.r,color.g,color.b,a).premul();
                        for k in 0..4 {target[k]=(c[k] as u16+raster::mul8(original[k] as u32,255-a as u32) as u16).min(255) as u8;}
                    }
                }
            }}
            if let (Some(source),Some(mut below))=(source,below) {
                document::draw_layer(&mut below,&source,255,self.options.blend);
                for y in 0..th {
                    let target=((y0+y)*w+x0)*4;
                    let start=y*tw*4;
                    dst.data_mut()[target..target+tw*4].copy_from_slice(&below.data()[start..start+tw*4]);
                }
            }
        }
    }
    #[cfg(test)] fn tile_count(&self)->usize {self.tiles.len()}
}

fn clip_segment(a:Pos2,b:Pos2,r:[f32;4])->Option<(f32,f32)> {
    let (mut lo,mut hi)=(0.0f32,1.0f32);
    for (start,end,min,max) in [(a.x,b.x,r[0],r[2]),(a.y,b.y,r[1],r[3])] {
        let d=end-start;
        if d.abs()<1e-8 {if start<min || start>max {return None;}}else{
            let (u,v)=((min-start)/d,(max-start)/d);
            lo=lo.max(u.min(v));hi=hi.min(u.max(v));
            if lo>hi {return None;}
        }
    }
    Some((lo,hi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;
    fn options()->Options {Options::from_settings(&ToolSettings::default())}
    fn render(points:&[Pos2],mut opts:Options)->Pixmap {
        opts.smoothing=false;
        let base=raster::new_pixmap(160,80);let mut dst=base.clone();
        BrushStroke::new(opts,Col::BLACK,Col::WHITE,false).render(&mut dst,&base,None,points,opts,true);
        dst
    }
    #[test] fn hardness_softens_the_edge_but_not_the_core() {
        let mut o=options();o.width=40.0;o.hardness=100.0;
        let hard=render(&[pos2(40.5,40.5)],o);
        o.hardness=0.0;let soft=render(&[pos2(40.5,40.5)],o);
        assert_eq!(soft.pixel(40,40).unwrap().alpha(),255);
        assert!(soft.pixel(55,40).unwrap().alpha()<hard.pixel(55,40).unwrap().alpha());
        assert_eq!(soft.pixel(70,40).unwrap().alpha(),0);
    }
    #[test] fn antialias_off_ignores_hardness() {
        let mut o=options();o.width=20.0;o.antialias=false;o.hardness=100.0;
        let a=render(&[pos2(30.5,30.5)],o);
        o.hardness=0.0;let b=render(&[pos2(30.5,30.5)],o);
        assert_eq!(a.data(),b.data());
        assert!(a.pixels().iter().all(|p|p.alpha()==0 || p.alpha()==255));
    }
    #[test] fn spacing_is_a_percentage_of_tip_width() {
        let mut o=options();o.width=10.0;o.spacing=200.0;o.antialias=false;
        let p=render(&[pos2(10.5,30.5),pos2(110.5,30.5)],o);
        for x in [10,30,50,70,90,110] {assert_eq!(p.pixel(x,30).unwrap().alpha(),255);}
        for x in [20,40,60,80,100] {assert_eq!(p.pixel(x,30).unwrap().alpha(),0);}
    }
    #[test] fn stamp_phase_survives_event_boundaries_and_preview_updates() {
        let mut o=options();o.width=12.0;o.spacing=35.0;o.smoothing=false;
        let base=raster::new_pixmap(160,80);let mut a=base.clone();let mut b=base.clone();
        let color=Col::rgba(50,80,120,100);
        let points:Vec<_>=(0..=100).map(|i|pos2(10.5+i as f32,30.5)).collect();
        let mut brush=BrushStroke::new(o,color,Col::WHITE,false);
        for i in 1..=points.len(){brush.render(&mut a,&base,None,&points[..i],o,i==points.len());}
        BrushStroke::new(o,color,Col::WHITE,false).render(&mut b,&base,None,&[points[0],*points.last().unwrap()],o,true);
        assert_eq!(a.data(),b.data());
        assert!(a.pixels().iter().all(|p|p.alpha()<=100));
    }
    #[test] fn smoothing_reduces_input_jitter_and_flushes_the_release_tail() {
        let mut o=options();o.width=3.0;o.hardness=100.0;o.spacing=15.0;
        let pts:Vec<_>=(0..60).map(|i|pos2(10.5+i as f32,30.5+if i%2==0 {2.0}else{-2.0})).collect();
        let base=raster::new_pixmap(160,80);let mut smooth=base.clone();let mut raw=base.clone();
        o.smoothing=true;let mut s=BrushStroke::new(o,Col::BLACK,Col::WHITE,false);
        s.render(&mut smooth,&base,None,&pts,o,true);
        o.smoothing=false;BrushStroke::new(o,Col::BLACK,Col::WHITE,false).render(&mut raw,&base,None,&pts,o,true);
        assert_ne!(smooth.data(),raw.data());
        assert!(smooth.pixel(69,28).unwrap().alpha()>0,"release point must be reached");
        let raw_outer:usize=(15..65).map(|x|raw.pixel(x,27).unwrap().alpha() as usize+raw.pixel(x,33).unwrap().alpha() as usize).sum();
        let smooth_outer:usize=(15..65).map(|x|smooth.pixel(x,27).unwrap().alpha() as usize+smooth.pixel(x,33).unwrap().alpha() as usize).sum();
        assert!(smooth_outer<raw_outer,"smoothing should reduce alternating excursions");
    }
    #[test] fn every_tool_blend_matches_the_existing_layer_blend_math() {
        for blend in LayerBlend::ALL {
            let mut base=raster::new_pixmap(8,8);base.fill(Col::rgba(100,160,220,170).skia());let mut actual=base.clone();
            let c=Col::rgba(210,60,90,130);let mut o=options();o.width=8.0;o.antialias=false;o.smoothing=false;o.blend=blend;
            BrushStroke::new(o,c,Col::WHITE,false).render(&mut actual,&base,None,&[pos2(3.5,3.5)],o,true);
            let mut src=raster::new_pixmap(8,8);src.fill(c.skia());let mut expected=base.clone();
            document::draw_layer(&mut expected,&src,255,blend);
            let a=actual.pixel(3,3).unwrap();let b=expected.pixel(3,3).unwrap();
            for (a,b) in [a.red(),a.green(),a.blue(),a.alpha()].into_iter().zip([b.red(),b.green(),b.blue(),b.alpha()]) {assert!((a as i16-b as i16).abs()<=1,"{}",blend.name());}
            assert!(actual.pixels().iter().all(|p|p.red()<=p.alpha() && p.green()<=p.alpha() && p.blue()<=p.alpha()));
        }
    }
    #[test] fn overwrite_uses_coverage_not_source_alpha_to_keep_edges() {
        let mut base=raster::new_pixmap(80,80);base.fill(Col::WHITE.skia());let mut dst=base.clone();
        let mut o=options();o.width=40.0;o.hardness=0.0;o.overwrite=true;
        BrushStroke::new(o,Col::TRANSPARENT,Col::WHITE,false).render(&mut dst,&base,None,&[pos2(40.5,40.5)],o,true);
        assert_eq!(dst.pixel(40,40).unwrap().alpha(),0);
        assert!(dst.pixel(55,40).unwrap().alpha()>0 && dst.pixel(55,40).unwrap().alpha()<255);
        assert_eq!(dst.pixel(70,40).unwrap().alpha(),255);
    }
    #[test] fn selection_clipping_mode_is_independent_of_tip_antialiasing() {
        let base=raster::new_pixmap(8,8);let mut mask=raster::full_mask(8,8);mask.data_mut().fill(100);
        let mut o=options();o.width=8.0;o.antialias=false;o.selection_antialias=true;
        let mut a=base.clone();BrushStroke::new(o,Col::BLACK,Col::WHITE,false).render(&mut a,&base,Some(&mask),&[pos2(3.5,3.5)],o,true);
        assert_eq!(a.pixel(3,3).unwrap().alpha(),100);
        o.selection_antialias=false;let mut b=base.clone();BrushStroke::new(o,Col::BLACK,Col::WHITE,false).render(&mut b,&base,Some(&mask),&[pos2(3.5,3.5)],o,true);
        assert_eq!(b.pixel(3,3).unwrap().alpha(),0);
    }
    #[test] fn short_strokes_on_large_images_allocate_only_local_tiles() {
        let o=options();let mut brush=BrushStroke::new(o,Col::BLACK,Col::WHITE,false);
        brush.feed(pos2(200.5,200.5),7000,7000);brush.feed(pos2(240.5,200.5),7000,7000);
        assert!(brush.tile_count()<8);
    }
    #[test] fn settings_rebuild_removes_old_wide_or_soft_coverage() {
        let base=raster::new_pixmap(160,80);let mut dst=base.clone();let mut o=options();o.width=40.0;
        let points=[pos2(40.5,40.5)];let mut s=BrushStroke::new(o,Col::BLACK,Col::WHITE,false);
        s.render(&mut dst,&base,None,&points,o,false);assert!(dst.pixel(55,40).unwrap().alpha()>0);
        o.width=4.0;s.render(&mut dst,&base,None,&points,o,true);assert_eq!(dst.pixel(55,40).unwrap().alpha(),0);
    }

    #[test] fn brush_preferences_round_trip_and_reject_malformed_values() {
        let mut settings=ToolSettings::default();
        settings.brush_width=6.5; settings.brush_hardness=34.0; settings.brush_spacing=150.0;
        settings.brush_smoothing=false; settings.brush_blend=LayerBlend::Reflect;
        settings.brush_fill=BrushFill::DiagonalCross; settings.selection_antialias=false;
        settings.overwrite=true;
        let mut restored=ToolSettings::default();
        restore_settings(&mut restored,&encode_settings(&settings));
        assert_eq!(Options::from_settings(&settings),Options::from_settings(&restored));
        let before=Options::from_settings(&restored);
        restore_settings(&mut restored,"broken json");
        assert_eq!(before,Options::from_settings(&restored));
        restore_settings(&mut restored,r#"{"width":-5,"spacing":99999,"hardness":"oops","fill":99999,"smoothing":"false"}"#);
        assert_eq!(restored.brush_width,1.0); assert_eq!(restored.brush_spacing,1000.0);
        assert_eq!(restored.brush_hardness,34.0); assert_eq!(restored.brush_fill,BrushFill::DiagonalCross);
        assert!(!restored.brush_smoothing);
        for fill in BrushFill::ALL {
            assert_eq!(BrushFill::from_id(fill.id()),fill);
            for (x,y) in [(3,4),(-3,-8),(i32::MIN,i32::MAX)] {
                assert_eq!(fill.secondary_at(x,y),fill.secondary_at(x.rem_euclid(8),y.rem_euclid(8)));
            }
        }
    }

    #[test] fn smoothing_is_identical_with_and_without_intermediate_previews() {
        let mut o=options();o.width=8.0;o.spacing=22.0;o.smoothing=true;
        let points:Vec<_>=(0..80).map(|i|pos2(10.5+i as f32,30.5+(i as f32*0.33).sin()*3.0)).collect();
        let base=raster::new_pixmap(160,80);let mut a=base.clone();let mut b=base.clone();
        let mut brush=BrushStroke::new(o,Col::rgba(50,100,200,110),Col::WHITE,false);
        for i in 1..=points.len() {brush.render(&mut a,&base,None,&points[..i],o,i==points.len());}
        BrushStroke::new(o,Col::rgba(50,100,200,110),Col::WHITE,false).render(&mut b,&base,None,&points,o,true);
        assert_eq!(a.data(),b.data());
    }

    #[test] fn all_blends_leave_uncovered_pixels_byte_exact() {
        for blend in LayerBlend::ALL {
            let mut base=raster::new_pixmap(160,80);base.fill(Col::rgba(73,117,191,130).skia());
            let mut actual=base.clone();let mut o=options();o.width=8.0;o.blend=blend;
            BrushStroke::new(o,Col::rgba(202,91,63,129),Col::WHITE,false).render(&mut actual,&base,None,&[pos2(40.5,40.5)],o,true);
            for (x,y) in [(0,0),(40,30),(60,40),(127,79),(159,79)] {
                assert_eq!(actual.pixel(x,y),base.pixel(x,y),"{} at ({x},{y})",blend.name());
            }
        }
    }

    #[test] #[ignore]
    fn long_stroke_timing() {
        let base=raster::new_pixmap(7000,1000);
        for (width,spacing,blend) in [(4.0,15.0,LayerBlend::Normal),(100.0,15.0,LayerBlend::Normal),(100.0,15.0,LayerBlend::Multiply)] {
            let mut dst=base.clone();let mut o=options();o.width=width;o.spacing=spacing;o.blend=blend;
            let points:Vec<_>=(0..700).map(|i|pos2(100.5+i as f32*9.0,500.5+(i as f32*0.08).sin()*80.0)).collect();
            let mut stroke=BrushStroke::new(o,Col::rgba(80,140,190,160),Col::WHITE,false);
            let start=std::time::Instant::now();let mut worst=std::time::Duration::ZERO;
            for i in 1..=points.len() {
                let frame=std::time::Instant::now();
                stroke.render(&mut dst,&base,None,&points[..i],o,i==points.len());
                worst=worst.max(frame.elapsed());
            }
            eprintln!("7000x1000 width={width} spacing={spacing}% {}: {:.1} ms total, {:.2} ms worst update, {} tiles",blend.name(),start.elapsed().as_secs_f64()*1000.0,worst.as_secs_f64()*1000.0,stroke.tile_count());
            assert!(stroke.tile_count()<400);
        }
    }
}
