// Todos os efeitos do fundo 3D. "fx/compilar.sh" gera os .cso que entram no programa.
Texture2D map : register(t0);       // nos efeitos do nome: r = distancia ate a borda da letra (0.5 = borda); g,b = relevo
SamplerState smp : register(s0);
cbuffer C : register(b0) { float4 cold, hot, mid; float t, pulse; float2 tilt; float4 k; };    // k.x = opacidade
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; float e : TEXCOORD1; };

V vs(float4 pos : POSITION, float2 uv : TEXCOORD0, float e : TEXCOORD1) { V o; o.pos = pos; o.uv = uv; o.e = e; return o; }

float hash(float2 p) { return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453); }
float noise(float2 p)
{
    float2 i = floor(p), f = frac(p);
    f = f * f * (3 - 2 * f);
    return lerp(lerp(hash(i), hash(i + float2(1, 0)), f.x), lerp(hash(i + float2(0, 1)), hash(i + float2(1, 1)), f.x), f.y);
}
float dist(float2 uv) { return (map.SampleLevel(smp, uv, 0).r - 0.5) * 128; }   // em px; dentro e positivo
// some antes da borda do desenho, para nao aparecer um retangulo
float edge(float2 uv) { float2 e = smoothstep(0, 0.09, uv) * smoothstep(0, 0.09, 1 - uv); return e.x * e.y; }
float4 light(float3 c, float cover) { c = saturate(c); return float4(c, saturate(max(cover, max(c.r, max(c.g, c.b))))); }

float fbm(float2 p)
{
    float v = 0, a = 0.5;
    for (int i = 0; i < 4; i++) { v += a * noise(p); p = p * 2.03 + 17.1; a *= 0.5; }
    return v;
}

// Contorno de neon com calor passando pelas bordas de cima.
float4 neon(V v) : SV_Target
{
    float2 uv = v.uv;
    float4 m = map.SampleLevel(smp, uv, 0);
    float d = (m.r - 0.5) * 128;
    float up = saturate(0.35 - (m.b - 0.5) * 2.2);
    float wave = smoothstep(0.42, 0.72, noise(uv * float2(5, 2.5) + float2(t * 0.35, -t * 0.5)));
    float heat = saturate(up * wave * (1 + pulse));
    float rise = 0;
    for (int i = 1; i <= 16; i++)
    {
        float2 p = uv + float2(0, i * 0.0065);
        float e = dist(p);
        rise = max(rise, exp(-e * e / 60) * (1 - i / 17.0) * smoothstep(0.45, 0.75, noise(p * float2(5, 2.5) + float2(t * 0.35, -t * 0.5))));
    }
    float core = exp(-d * d / 14);
    float halo = exp(-abs(d) / (10 + 16 * pulse)) * (d < 0 ? 1 : 0.4);
    float3 warm = lerp(hot.rgb * 1.2, float3(1, 0.95, 0.75), 0.45);
    float3 c = cold.rgb * halo * (0.75 + 0.5 * pulse) + lerp(cold.rgb * 1.25 + 0.12, warm, heat) * core * 1.25 + cold.rgb * rise * 0.55;
    return (light(c * edge(uv), smoothstep(-1, 2, d) * 0.82)) * k.x;
}

// A letra deixa um rastro de calor que sobe de um lado e desce do outro.
float4 flame(V v) : SV_Target
{
    float2 uv = v.uv;
    float side = clamp(sin(uv.x * 4.4 + t * 0.32) * 2.6, -1, 1);
    float lick = 0.65 + 0.7 * noise(float2(uv.x * 16, t * 0.9)) + 0.25 * pulse;
    float h = 0;
    for (int i = 0; i < 30; i++)
    {
        float s = i / 30.0;
        float2 p = uv - float2(0.05 * s * s * sin(t * 0.5 + uv.y * 3), side * s * 0.36 * lick);
        float e = dist(p);
        // a profundidade na letra diz onde o rastro entrou nela, entre um passo e outro: sem isso ele sai em degraus
        h = max(h, smoothstep(-3, 2, e) * (1 - s + clamp(e, 0, 5.8 * lick) / (173 * lick)));
    }
    h = saturate(h * (0.94 + 0.12 * noise(uv * 9 + t)));
    float3 pale = lerp(cold.rgb, float3(1, 1, 1), 0.72);
    float3 c = cold.rgb * smoothstep(0, 0.32, h);
    c = lerp(c, pale, smoothstep(0.3, 0.52, h));
    c = lerp(c, hot.rgb * 1.25, smoothstep(0.52, 0.68, h));
    c = lerp(c, hot.rgb * 0.12, smoothstep(0.76, 0.98, h));
    float d = dist(uv);
    c = lerp(c, cold.rgb * 0.16, smoothstep(1, 5, d));
    c += pale * exp(-d * d / 9) * 0.95 + cold.rgb * exp(-abs(d) / 15) * 0.35 * (1 + pulse);
    return (light(c * edge(uv), max(smoothstep(0.02, 0.5, h) * edge(uv), smoothstep(-1, 2, d)))) * k.x;
}

// Letra inflada e brilhante, com espessura e reflexos que acompanham o mouse.
float4 chrome(V v) : SV_Target
{
    float2 uv = v.uv;
    float2 dir = float2(-0.0009 - tilt.x * 0.0011, -0.0042 + tilt.y * 0.0016);
    float body = 0, depth = 0;
    for (int i = 1; i <= 12; i++)
    {
        float a = smoothstep(-1.5, 1.5, dist(uv + dir * i));
        body = max(body, a);
        depth = max(depth, a * (1 - i / 13.0));
    }
    float4 m = map.SampleLevel(smp, uv, 0);
    float d = (m.r - 0.5) * 128, face = smoothstep(-1.2, 1.2, d);
    float2 n = (m.gb - 0.5) * 2;
    float nz = sqrt(saturate(1 - dot(n, n)));
    float2 r = n * (1 + nz) + tilt * 0.35 + float2(sin(t * 0.4) * 0.12, cos(t * 0.33) * 0.08);
    float key = smoothstep(0.42, 0.6, -r.y + r.x * -0.35) * smoothstep(1.5, 1.05, -r.y);
    float strip = smoothstep(0.5, 0.56, r.y + r.x * 0.2) * smoothstep(0.82, 0.74, r.y + r.x * 0.2);
    float rim = pow(1 - nz, 2.2);
    float3 deep = cold.rgb * 0.42, base = lerp(deep, cold.rgb * 1.08, saturate(0.62 - r.y * 0.55));
    float3 c = base + key * 0.72 + strip * lerp(cold.rgb, float3(1, 1, 1), 0.5) * 0.4 + rim * lerp(hot.rgb, float3(1, 1, 1), 0.3) * 0.75;
    float glint = pow(saturate(1 - length(r - float2(-0.35 + 0.1 * sin(t * 0.7), -0.72))), 9);
    c += glint * 1.6;
    float3 side = lerp(hot.rgb * 0.35, lerp(hot.rgb, float3(1, 1, 1), 0.35), depth);
    float3 glow = lerp(cold.rgb, hot.rgb, 0.35) * exp(-max(-d, 0) / (16 + 18 * pulse)) * (0.32 + 0.5 * pulse) * edge(uv);
    float3 o = lerp(lerp(glow, side, body), c, face);
    return (light(o, max(face, body))) * k.x;
}

// Fumaca escura iluminada por duas luzes da cor da capa, com poeira brilhante.
float dust(float2 p, float size)
{
    float2 i = floor(p), f = frac(p) - 0.5;
    float h = hash(i);
    float2 o = float2(hash(i + 3.1), hash(i + 7.7)) * 0.7 - 0.35;
    float on = step(0.72, h) * (0.55 + 0.45 * sin(t * (0.6 + h) + h * 40));
    return on * smoothstep(size, 0, length(f - o));
}
float4 smoke(V v) : SV_Target
{
    float2 uv = v.uv;
    float2 p = float2(uv.x * 1.78, uv.y) - tilt * 0.02;
    float q = fbm(p * 1.6 + float2(t * 0.03, -t * 0.045));
    float s = smoothstep(0.34, 0.86, fbm(p * 2.3 + q * 1.9 + float2(-t * 0.02, t * 0.012)));
    float a = exp(-dot((uv - float2(0.2, 0.14)) * float2(1.5, 1.9), (uv - float2(0.2, 0.14)) * float2(1.5, 1.9)) * 3);
    float b = exp(-dot((uv - float2(0.84, 0.72)) * float2(1.4, 1.6), (uv - float2(0.84, 0.72)) * float2(1.4, 1.6)) * 2.6);
    float mid = exp(-dot((uv - float2(0.5, 0.27)) * float2(1.9, 3.2), (uv - float2(0.5, 0.27)) * float2(1.9, 3.2)));
    float3 c = cold.rgb * 0.022 + s * (hot.rgb * a * 0.42 + cold.rgb * b * 0.6 + cold.rgb * 0.05);
    c += cold.rgb * mid * (0.05 + 0.13 * pulse);
    c += (dust(p * 13 + float2(t * 0.05, t * 0.11), 0.1) * lerp(hot.rgb, 1, 0.4) + dust(p * 24 + float2(-t * 0.06, t * 0.16), 0.13) * cold.rgb * 0.7) * (0.35 + a + b) * (0.6 + 0.6 * pulse);
    c += (hash(uv * 913 + frac(t)) - 0.5) / 200;       // quebra as faixas do degrade
    return (float4(saturate(c), 1)) * k.x;
}

// Capa desfocada que escorre devagar, com luz que acompanha a musica.
float4 liquid(V v) : SV_Target
{
    float2 uv = v.uv;
    float2 p = float2(uv.x * 1.78, uv.y);
    float2 a = float2(noise(p * 1.3 + float2(t * 0.06, t * 0.04)), noise(p * 1.3 + float2(7.3 - t * 0.05, 2.1 + t * 0.06))) - 0.5;
    float2 b = float2(noise(p * 2.1 + a * 2.4 + float2(-t * 0.07, 4.7)), noise(p * 2.1 + a * 2.4 + float2(9.2, t * 0.08))) - 0.5;
    float2 q = clamp(uv + a * 0.75 + b * 0.35 - tilt * 0.015, 0.03, 0.97);
    float3 c = map.SampleLevel(smp, q, 0).rgb;
    float fold = noise(p * 1.7 + b * 3 + t * 0.05);
    c *= 0.5 + 0.45 * fold + 0.22 * pulse;
    float2 w = uv - 0.5;
    c *= 1 - dot(w, w) * 1.1;
    c += (hash(uv * 913 + frac(t)) - 0.5) / 160;
    return (float4(saturate(c), 1)) * k.x;
}

// Fumaca so nas bordas da tela, na cor do nome da musica; o centro fica limpo.
float4 fog(V v) : SV_Target
{
    float2 uv = v.uv;
    float2 p = float2(uv.x * 1.78, uv.y) - tilt * 0.02, o = (uv - 0.5) * 2;
    float q = fbm(p * 1.5 + float2(t * 0.04, -t * 0.05));
    float s = smoothstep(0.28, 0.8, fbm(p * 2.2 + q * 2.0 + float2(-t * 0.03, t * 0.02)));
    float r = length(o * float2(0.86, 0.92)) + (q - 0.5) * 0.35;      // a borda de dentro ondula com a fumaca
    float ring = smoothstep(0.58, 1.12, r);
    float a = saturate(ring * (0.3 + 0.7 * s) * (0.85 + 0.15 * pulse));
    float3 c = cold.rgb * (0.55 + 0.45 * s) + (hash(uv * 913 + frac(t)) - 0.5) / 120;
    return (float4(saturate(c) * a, a)) * k.x;
}

// Imagem pronta. k.y diferente de zero mostra so a metade da frente (1) ou de tras (-1) do anel.
float4 image(V v) : SV_Target
{
    if (k.y != 0) clip(v.e * k.y);
    return map.Sample(smp, v.uv) * k.x;
}

float4 flat(V v) : SV_Target { return float4(cold.rgb, 1) * k.x; }

// Sobre o clipe: mais escuro (k.y), com a cor da capa (k.z) e as bordas fechadas (k.w).
float4 veil(V v) : SV_Target
{
    float g = (v.uv.x + v.uv.y) / 2;
    float4 c = g < 0.5 ? lerp(float4(cold.rgb, 0.75), float4(mid.rgb, 0.3), g * 2) : lerp(float4(mid.rgb, 0.3), float4(hot.rgb, 0.45), g * 2 - 1);
    float ta = c.a * k.z, fa = saturate((length((v.uv - 0.5) / float2(0.78, 0.82)) - 0.45) / 0.55) * 0.667 * k.w;
    float4 o = float4(c.rgb * ta, ta + k.y * (1 - ta));
    return float4(o.rgb * (1 - fa), fa + o.a * (1 - fa));
}

// As 34 ondas do painel; k.y = quanto elas se mexem.
float4 wave(V v) : SV_Target
{
    const float slot = 434.0 / 33;
    float2 p = v.uv * float2(452, 72) - 6;
    float i = clamp(floor((p.x + (slot - 6) / 2) / slot), 0, 33);
    float centre = 1 - abs(i - 16.5) / 24, w = 0.5 + 0.5 * sin(t * (1.6 + fmod(i, 5) * 0.35) + i * 1.1);
    float h = 60 * (0.08 + (0.16 + 0.76 * w) * centre * k.y);
    float2 q = abs(p - float2(i * slot + 3, 30)) - float2(0, max(h / 2 - 3, 0));
    float d = length(max(q, 0)) - 3;
    return float4(cold.rgb, 1) * saturate(0.5 - d / fwidth(p.x)) * k.x;
}

// Face do bloco: a capa, ou um degrade enquanto ela nao chega (k.y = 0), com um brilho no canto. k.zw = corte da imagem.
float4 face(V v) : SV_Target
{
    float3 c = k.y > 0 ? map.Sample(smp, (v.uv - 0.5) * k.zw + 0.5).rgb : lerp(mid.rgb, cold.rgb, v.uv.y);
    float s = saturate(1 - dot(v.uv, float2(0.5, 0.35)) / 0.3725) * 0.243;
    return float4(lerp(c, float3(1, 1, 1), s), 1);
}
