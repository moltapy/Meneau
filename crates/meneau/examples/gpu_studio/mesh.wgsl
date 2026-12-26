// Six outward-facing quads, with a fixed pitch and an orbiting camera.
struct Vertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) normal: vec3<f32>,
}
fn rotate(p: vec3<f32>, a: f32) -> vec3<f32> {
    let q = vec3f(p.x*cos(a)-p.z*sin(a), p.y, p.x*sin(a)+p.z*cos(a));
    return vec3f(q.x, q.y*0.921061-q.z*0.389418, q.z*0.921061+q.y*0.389418);
}
@vertex fn vertex(@builtin(vertex_index) i:u32, @builtin(instance_index) state:u32) -> Vertex {
    let axes = array(vec3f(1,0,0),vec3f(0,1,0),vec3f(0,0,1));
    let corners = array(vec2f(-1,-1),vec2f(1,-1),vec2f(1,1),vec2f(-1,-1),vec2f(1,1),vec2f(-1,1));
    let f=i/6u;
    let sign_n=select(-1.0,1.0,f<3u);
    let n=axes[f%3u]*sign_n;
    let u=axes[(f+1u)%3u];
    let v=cross(n,u);
    let uv=corners[i%6u];
    let angle=f32(state%8192u)*0.001;
    let aspect=f32(state/8192u)/1024.0;
    let p=rotate(n+uv.x*u+uv.y*v,angle);
    let z=5.0-p.z;
    var out:Vertex;
    out.clip=vec4f(p.xy*vec2f(min(1.0,1.0/aspect),min(1.0,aspect))*2.1,z-1.0,z);
    out.normal=rotate(n,angle);
    out.uv=uv;
    return out;
}
@fragment fn fragment(in:Vertex)->@location(0) vec4f {
    let l=normalize(vec3f(-0.42,0.78,0.61));
    let light=0.36+0.64*max(0.0,dot(in.normal,l));
    let grid=abs(fract(in.uv*4.0+0.5)-0.5)/max(fwidth(in.uv*4.0),vec2f(0.00001));
    let line=1.0-smoothstep(0.0,1.1,min(grid.x,grid.y));
    let base=mix(vec3f(0.11,0.65,0.72)*light,vec3f(0.64,0.97,0.96),0.64*line);
    return vec4f(base,1.0);
}
