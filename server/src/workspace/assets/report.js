/*
 * Workbench report script (_shared/report.js): an image viewer for Workspace reports.
 *
 * Include it from a card folder next to the stylesheet, which also styles the viewer:
 *
 *   <link rel="stylesheet" href="../_shared/report.css">
 *   <script defer src="../_shared/report.js"></script>
 *
 * Every <img> that is not part of a link becomes zoomable: a click, Enter or Space
 * opens it in a modal viewer fitted to the window, the arrow keys go through all of
 * them, and the toolbar switches to actual size, opens the original or downloads it.
 * No dependencies and no network requests. Loading the script twice does nothing more;
 * its only global is the flag that makes sure of that.
 */
(function () {
  'use strict';

  var FLAG = '__workbenchReportViewer';
  if (window[FLAG]) return;
  window[FLAG] = true;

  var MARK = 'data-wb-zoom';
  var ui = null; // the viewer's elements, built on first use
  var list = []; // the images the arrows go through
  var at = 0;
  var opener = null;

  function zoomable(img) {
    return img.tagName === 'IMG' && !img.closest('a[href]') && !img.closest('.wb-lightbox');
  }

  function prepare(img) {
    if (!zoomable(img)) return;
    img.setAttribute(MARK, '');
    if (!img.hasAttribute('tabindex')) img.tabIndex = 0;
  }

  function scan(node) {
    if (node.nodeType !== 1) return;
    if (node.tagName === 'IMG') {
      prepare(node);
      return;
    }
    var found = node.getElementsByTagName('img');
    for (var i = 0; i < found.length; i++) prepare(found[i]);
  }

  function zoomables() {
    var all = document.querySelectorAll('img[' + MARK + ']');
    var out = [];
    for (var i = 0; i < all.length; i++) if (zoomable(all[i])) out.push(all[i]);
    return out;
  }

  function urlOf(img) {
    return img.currentSrc || img.src || '';
  }

  /** The last path segment of an http(s) or file URL, decoded; '' for anything else. */
  function fileName(url) {
    var u;
    try {
      u = new URL(url, document.baseURI);
    } catch (e) {
      return '';
    }
    if (!/^(https?|file):$/.test(u.protocol)) return '';
    var last = u.pathname.slice(u.pathname.lastIndexOf('/') + 1);
    try {
      return decodeURIComponent(last);
    } catch (e) {
      return last;
    }
  }

  function make(tag, cls, text) {
    var node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text) node.textContent = text;
    return node;
  }

  function button(label, title, onClick) {
    var b = make('button', 'wb-lightbox-btn', label);
    b.type = 'button';
    b.title = title;
    b.setAttribute('aria-label', title);
    b.addEventListener('click', onClick);
    return b;
  }

  function build() {
    var dialog = make('dialog', 'wb-lightbox');
    dialog.setAttribute('aria-label', 'Image viewer');
    var caption = make('span', 'wb-lightbox-caption');
    var count = make('span', 'wb-lightbox-count');
    var prev = button('‹', 'Previous image (←)', function () { go(-1); });
    var next = button('›', 'Next image (→)', function () { go(1); });
    var size = button('1:1', 'Actual size', toggleSize);
    var original = make('a', 'wb-lightbox-btn', 'Open original');
    original.target = '_blank';
    original.rel = 'noopener';
    original.title = 'Open the image in a new tab';
    // A browser that will not download from here opens the image in a new tab instead.
    var download = make('a', 'wb-lightbox-btn', 'Download');
    download.target = '_blank';
    download.rel = 'noopener';
    var close = button('×', 'Close (Esc)', function () { dialog.close(); });
    var bar = make('div', 'wb-lightbox-bar');
    bar.append(caption, count, prev, next, size, original, download, close);

    var stage = make('div', 'wb-lightbox-stage');
    stage.tabIndex = -1;
    var img = make('img', 'wb-lightbox-img');
    img.alt = '';
    stage.appendChild(img);
    var status = make('div', 'wb-lightbox-status');
    status.setAttribute('role', 'status');
    dialog.append(bar, stage, status);

    img.addEventListener('click', toggleSize);
    img.addEventListener('load', function () { hint(false); });
    img.addEventListener('error', function () { if (img.getAttribute('src')) hint(true); });
    // The empty area around the picture closes, like the backdrop of a popup would.
    dialog.addEventListener('click', function (e) {
      if (e.target === dialog || e.target === stage) dialog.close();
    });
    dialog.addEventListener('keydown', function (e) {
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      if (e.key === 'ArrowLeft') go(-1);
      else if (e.key === 'ArrowRight') go(1);
      else return;
      e.preventDefault();
    });
    dialog.addEventListener('close', function () {
      document.documentElement.classList.remove('wb-lightbox-open');
      var back = opener;
      opener = null;
      if (back && back.isConnected) back.focus();
    });
    document.body.appendChild(dialog);
    return { dialog: dialog, caption: caption, count: count, prev: prev, next: next, size: size, original: original, download: download, stage: stage, img: img, status: status };
  }

  function hint(failed) {
    ui.status.classList.toggle('is-error', failed);
    if (failed) {
      ui.status.textContent = 'This image could not be loaded here. Try Open original.';
    } else {
      ui.status.textContent = (list.length > 1 ? '← → browse · ' : '') + 'click the image or 1:1 for actual size · Esc closes';
    }
  }

  function setActual(actual) {
    ui.stage.classList.toggle('is-actual', actual);
    ui.size.textContent = actual ? 'Fit' : '1:1';
    ui.size.title = actual ? 'Fit to the window' : 'Actual size';
    ui.size.setAttribute('aria-label', ui.size.title);
    ui.size.setAttribute('aria-pressed', actual ? 'true' : 'false');
  }

  function toggleSize() {
    setActual(!ui.stage.classList.contains('is-actual'));
  }

  function show(i) {
    at = (i % list.length + list.length) % list.length;
    var source = list[at];
    var url = urlOf(source);
    var name = fileName(url);
    var label = (source.getAttribute('alt') || '').trim() || name || 'image';
    setActual(false);
    ui.caption.textContent = label;
    ui.caption.title = label;
    ui.count.textContent = (at + 1) + ' / ' + list.length;
    ui.prev.disabled = ui.next.disabled = list.length < 2;
    ui.original.href = url;
    ui.download.href = url;
    ui.download.setAttribute('download', name || 'image');
    ui.status.classList.remove('is-error');
    ui.status.textContent = 'Loading…';
    ui.img.alt = label;
    ui.img.src = url;
    if (!url) hint(true);
    else if (ui.img.complete && ui.img.naturalWidth) hint(false);
    ui.stage.scrollTop = ui.stage.scrollLeft = 0;
  }

  function go(step) {
    if (list.length > 1) show(at + step);
  }

  function open(img) {
    if (!ui) ui = build();
    list = zoomables();
    var i = list.indexOf(img);
    if (i < 0) return;
    opener = img;
    show(i);
    document.documentElement.classList.add('wb-lightbox-open');
    if (!ui.dialog.open) {
      if (typeof ui.dialog.showModal === 'function') ui.dialog.showModal();
      else ui.dialog.setAttribute('open', '');
    }
    ui.stage.focus({ preventScroll: true });
  }

  function onClick(e) {
    if (e.defaultPrevented || e.button !== 0 || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    var img = e.target && e.target.closest ? e.target.closest('img[' + MARK + ']') : null;
    if (!img || !zoomable(img)) return;
    e.preventDefault();
    open(img);
  }

  function onKey(e) {
    if (e.key !== 'Enter' && e.key !== ' ' && e.key !== 'Spacebar') return;
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    var img = e.target;
    if (!img || img.tagName !== 'IMG' || !img.hasAttribute(MARK) || !zoomable(img)) return;
    e.preventDefault();
    open(img);
  }

  function start() {
    scan(document.body || document.documentElement);
    document.addEventListener('click', onClick);
    document.addEventListener('keydown', onKey);
    new MutationObserver(function (records) {
      for (var r = 0; r < records.length; r++) {
        var added = records[r].addedNodes;
        for (var n = 0; n < added.length; n++) scan(added[n]);
      }
    }).observe(document.documentElement, { childList: true, subtree: true });
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true });
  else start();
})();
