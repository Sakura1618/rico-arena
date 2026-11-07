// Throwaway: the Rapier comparison scene on Box2D v3, one thread, 60 Hz, 4 sub-steps.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>
#include "box2d/box2d.h"

static uint32_t seed = 0x2545F491u;
static uint32_t next(void) {
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}

static void wall(b2WorldId world, float x, float y, float hx, float hy) {
    b2BodyDef body = b2DefaultBodyDef();
    body.position = (b2Vec2){x, y};
    b2BodyId id = b2CreateBody(world, &body);
    b2ShapeDef shape = b2DefaultShapeDef();
    shape.material.restitution = 1.0f;
    shape.material.friction = 0.0f;
    b2Polygon box = b2MakeBox(hx, hy);
    b2CreatePolygonShape(id, &shape, &box);
}

int main(void) {
    b2WorldDef def = b2DefaultWorldDef();
    def.gravity = (b2Vec2){0.0f, 0.0f};
    b2WorldId world = b2CreateWorld(&def);
    b2World_SetRestitutionThreshold(world, 0.0f);

    const float t = 0.026f;
    for (int r = 0; r <= 5; r++) {
        for (int c = 0; c < 7; c++) {
            if (r == 0 || r == 5 || next() % 4 == 0) wall(world, c + 0.5f, r, 0.5f + t, t);
        }
    }
    for (int r = 0; r < 5; r++) {
        for (int c = 0; c <= 7; c++) {
            if (c == 0 || c == 7 || next() % 4 == 0) wall(world, c, r + 0.5f, t, 0.5f + t);
        }
    }

    b2BodyId tanks[2];
    for (int i = 0; i < 2; i++) {
        b2BodyDef body = b2DefaultBodyDef();
        body.type = b2_dynamicBody;
        body.position = (b2Vec2){1.5f + 4.0f * i, 2.5f};
        tanks[i] = b2CreateBody(world, &body);
        b2ShapeDef shape = b2DefaultShapeDef();
        shape.material.friction = 0.1f;
        b2Polygon box = b2MakeBox(0.177f, 0.167f);
        b2CreatePolygonShape(tanks[i], &shape, &box);
    }
    for (int i = 0; i < 10; i++) {
        float angle = i * 0.7f;
        b2BodyDef body = b2DefaultBodyDef();
        body.type = b2_dynamicBody;
        body.isBullet = true;
        body.position = (b2Vec2){1.0f + i % 5, 1.0f + i / 5};
        body.linearVelocity = (b2Vec2){cosf(angle) * 1.875f, sinf(angle) * 1.875f};
        b2BodyId id = b2CreateBody(world, &body);
        b2ShapeDef shape = b2DefaultShapeDef();
        shape.material.restitution = 1.0f;
        shape.material.friction = 0.0f;
        b2Circle circle = {{0.0f, 0.0f}, 0.031f};
        b2CreateCircleShape(id, &shape, &circle);
    }

    const int ticks = 200000;
    struct timespec a, b;
    clock_gettime(CLOCK_MONOTONIC, &a);
    for (int tick = 0; tick < ticks; tick++) {
        if (tick % 2 == 0) {
            for (int i = 0; i < 2; i++) {
                uint32_t r = next();
                b2Rot rot = b2Body_GetRotation(tanks[i]);
                float speed = 1.595f * ((float)(r % 3) - 1.0f);
                b2Body_SetLinearVelocity(tanks[i], (b2Vec2){rot.c * speed, rot.s * speed});
                b2Body_SetAngularVelocity(tanks[i], 5.0f * (float)((r >> 8) % 3) - 5.0f);
            }
        }
        b2World_Step(world, 1.0f / 60.0f, 4);
    }
    clock_gettime(CLOCK_MONOTONIC, &b);
    double seconds = (b.tv_sec - a.tv_sec) + (b.tv_nsec - a.tv_nsec) * 1e-9;
    printf("box2d v3: %.0f ticks/s, %.2f us/tick\n", ticks / seconds, seconds * 1e6 / ticks);
    return 0;
}
