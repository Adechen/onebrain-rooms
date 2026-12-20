import assert from 'node:assert/strict';
import {
  CHAT_ATTACHMENT_ACCEPT,
  isAllowedAttachment,
  isImageAttachment,
  uploadFailureKey,
} from './chatAttachmentUtils';

const file = (name: string, type = '') => new File(['x'], name, { type });
const archive = file('頁面.WebArchive', 'application/x-webarchive');

// Safari's saved pages can be picked, dropped and pasted, as files not images.
assert.ok(CHAT_ATTACHMENT_ACCEPT.split(',').includes('.webarchive'));
assert.equal(isAllowedAttachment(archive), true);
assert.equal(isImageAttachment(archive), false);
assert.equal(isAllowedAttachment(file('a.md')), true);
assert.equal(isAllowedAttachment(file('a.png')), true);
assert.equal(isAllowedAttachment(file('a.zip', 'application/zip')), false);

// Only a refused upload that holds one is blamed on it.
assert.equal(uploadFailureKey([file('a.md'), archive], 400), 'attachment.webArchiveFailed');
assert.equal(uploadFailureKey([archive], 413), 'attachment.webArchiveFailed');
assert.equal(uploadFailureKey([archive], 500), 'attachment.uploadFailed');
assert.equal(uploadFailureKey([archive]), 'attachment.uploadFailed');
assert.equal(uploadFailureKey([file('a.md')], 400), 'attachment.uploadFailed');

console.log('chatAttachmentUtils tests passed');
