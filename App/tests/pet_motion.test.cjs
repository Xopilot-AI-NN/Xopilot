const { readFileSync } = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');
const test = require('node:test');
const path = require('node:path');
const createPetMotion = vm.runInNewContext(
    readFileSync(path.join(__dirname, '../app/shared/pet_motion.js'), 'utf8') + '\ncreatePetMotion',
);

test('idle, moving walk, rest and sleep; click wakes the pet', () => {
    const motion = createPetMotion(false);
    motion.resize(400, 200);
    assert.equal(motion.pet.state, 'idle');
    motion.advance(2200);
    assert.equal(motion.pet.state, 'walk');
    const x = motion.pet.x;
    motion.advance(100);
    assert(motion.pet.x < x);
    motion.advance(3500);
    assert.equal(motion.pet.state, 'idle');
    motion.advance(2200);
    assert.equal(motion.pet.state, 'sleep');
    assert(motion.grab(1, 0, 0));
    motion.move(1, 2, 0);
    assert(motion.release(1, false));
    assert.equal(motion.pet.state, 'walk');
});

test('drag uses one pointer, stays within bounds and does not activate on release', () => {
    const motion = createPetMotion(false);
    motion.resize(100, 100);
    assert(motion.grab(1, 10, 10));
    assert(!motion.grab(2, 10, 10));
    const x = motion.pet.x;
    motion.move(2, 900, 900);
    assert.equal(motion.pet.x, x);
    assert(!motion.release(2, false));
    motion.advance(5000);
    assert.equal(motion.pet.state, 'idle');
    motion.move(1, -900, 900);
    assert.equal(motion.pet.x, 0);
    assert.equal(motion.pet.y, 100);
    assert(motion.release(1, false));
    assert.equal(motion.pet.state, 'idle');
    motion.resize(5, 6);
    assert.equal(motion.pet.y, 6);
    motion.advance(2200);
    motion.advance(40);
    assert.equal(motion.pet.direction, 1);
    motion.advance(40);
    assert(motion.pet.x > 0);
});

test('cancellation does not wake the pet and reduced motion disables walking displacement', () => {
    const motion = createPetMotion(true);
    motion.resize(200, 200);
    const x = motion.pet.x;
    motion.advance(2200);
    motion.advance(3600);
    assert.equal(motion.pet.x, x);
    motion.advance(2200);
    assert.equal(motion.pet.state, 'sleep');
    assert(motion.grab(1, 0, 0));
    assert(motion.release(1, true));
    assert.equal(motion.pet.state, 'sleep');
    motion.advance(5400);
    assert.equal(motion.pet.state, 'walk');
});
