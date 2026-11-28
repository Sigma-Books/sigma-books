<!--
	Fusion de deux tiers et rupture de fusion (administrateur : l'interface masque, le serveur
	décide, avec ré-authentification). La fusion est un lien en ajout seul : le tiers source est
	archivé, aucune écriture n'est réécrite (le tiers fait partie du contenu protégé des lignes
	validées), et les lettrages, l'échéancier et les éditions lisent le tiers cible. Elle se défait par
	une rupture, jamais par une suppression (ADR 0031 point 6).

	Choix repris de Tryton (`replace_ask_form.xml:5-8` : tiers à remplacer, tiers qui le remplace ;
	avertissement si les noms ou identifiants diffèrent, `party/party.py:1191-1216`). Les cibles
	proposées viennent de la liste paginée de l'API (aucune recherche côté serveur) : simple aide au
	choix, le serveur contrôle seul la compatibilité.
-->
<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { resolve } from '$app/paths';
	import { ActionSensible } from '#lib/action-tiers.ts';
	import {
		fusionnerTiers,
		listerPageTiers,
		rompreFusionTiers,
		type FicheTiers,
		type ResultatFusion
	} from '#lib/api/tiers.ts';
	import { lireUuid, type Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { ChargeurTiers } from '#lib/chargeur-tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import { executerSensible } from '#lib/reauthentification.svelte.ts';
	import {
		BORNES,
		candidatsFusion,
		diagnostiquerMotif,
		libelleTypeTiers,
		messageProbleme
	} from '#lib/tiers.ts';
	import AvertissementsTiers from './AvertissementsTiers.svelte';
	import MessagesAction from './MessagesAction.svelte';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		fiche: FicheTiers;
		/** Relit la fiche après une action (ne doit pas faire échouer l'action). */
		onrelire: () => Promise<void>;
	}

	let { cabinet, dossier, fiche, onrelire }: Props = $props();

	// --- Fusion de ce tiers dans un autre ---
	let recherche = $state('');
	let cibleId = $state('');
	let motif = $state('');
	let tente = $state(false);
	let zoneFusion = $state<HTMLElement>();
	let titreConfirmation = $state<HTMLElement>();

	const chargeur = new ChargeurTiers(
		{ lirePage: (apres) => listerPageTiers(api, cabinet, dossier, apres) },
		() => (liste = chargeur.vue)
	);
	let liste = $state(chargeur.vue);
	let candidatsDemandes = $state(false);

	const fusion = new ActionSensible<ResultatFusion>(
		{
			executer: () => {
				const cible = lireUuid(cibleId);
				if (cible === null) throw new TypeError('cible');
				return fusionnerTiers(api, cabinet, dossier, fiche.id, cible, motif.trim());
			},
			executerSensible,
			actualiser: () => onrelire()
		},
		() => (vueFusion = fusion.vue)
	);
	let vueFusion = $state(fusion.vue);

	// --- Rupture de la fusion dont ce tiers est la source ---
	let motifRupture = $state('');
	let tenteRupture = $state(false);
	let zoneRupture = $state<HTMLElement>();
	const rupture = new ActionSensible<ResultatFusion>(
		{
			executer: () => rompreFusionTiers(api, cabinet, dossier, fiche.id, motifRupture.trim()),
			executerSensible,
			actualiser: () => onrelire()
		},
		() => (vueRupture = rupture.vue)
	);
	let vueRupture = $state(rupture.vue);

	onMount(() => () => {
		chargeur.detruire();
		fusion.detruire();
		rupture.detruire();
	});

	const candidats = $derived(candidatsFusion(liste.tiers, fiche, recherche));
	const cible = $derived(liste.tiers.find((t) => t.id === cibleId) ?? null);
	const problemeMotif = $derived(tente ? diagnostiquerMotif(motif) : null);
	const problemeRupture = $derived(tenteRupture ? diagnostiquerMotif(motifRupture) : null);

	/** Amène le focus sur un élément (après un changement d'écran, le bouton cliqué a disparu). */
	async function focaliser(id: string): Promise<void> {
		await tick();
		document.getElementById(id)?.focus();
	}

	async function chercherCibles(): Promise<void> {
		candidatsDemandes = true;
		await focaliser('fusion-recherche');
		await chargeur.charger();
	}

	async function continuerFusion(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		tente = true;
		if (cible === null || diagnostiquerMotif(motif) !== null) return;
		fusion.preparer();
		await tick();
		titreConfirmation?.focus();
	}

	async function lancerFusion(): Promise<void> {
		await fusion.confirmer();
		await tick();
		zoneFusion?.focus();
	}

	async function continuerRupture(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		tenteRupture = true;
		if (diagnostiquerMotif(motifRupture) !== null) return;
		rupture.preparer();
		await focaliser('rupture-confirmation');
	}

	async function modifierFusion(): Promise<void> {
		fusion.retour();
		await focaliser('fusion-motif');
	}

	async function modifierRupture(): Promise<void> {
		rupture.retour();
		await focaliser('rupture-motif');
	}

	async function autreFusion(): Promise<void> {
		fusion.recommencer();
		await focaliser('titre-fusion');
	}

	async function fermerRupture(): Promise<void> {
		rupture.recommencer();
		await focaliser('titre-rupture');
	}

	async function lancerRupture(): Promise<void> {
		await rupture.confirmer();
		await tick();
		zoneRupture?.focus();
	}
</script>

<section aria-labelledby="titre-fusion">
	<h2 id="titre-fusion" tabindex="-1">Fusion avec un autre tiers</h2>
	<p class="aide">{traduire('tiers.fusion.explication')}</p>

	<MessagesAction
		vue={vueFusion}
		contexte="fusion"
		echec="La fusion n’a pas été faite."
		reauthAnnulee={traduire('tiers.fusion.reauth_annulee')}
		incertaine={traduire('tiers.fusion.incertaine')}
		bind:zone={zoneFusion}
	/>

	{#if vueFusion.phase === 'fait'}
		{#if vueFusion.resultat}
			{@const r = vueFusion.resultat}
			<div class="message message-succes" role="status">
				<p>
					Fusion enregistrée : ce tiers est
					{r.source_archivee ? 'archivé et ' : ''}lu désormais comme le tiers cible dans les
					lettrages, l’échéancier et les éditions. Aucune écriture n’a été modifiée.
				</p>
				<p>
					<a href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}&tiers=${r.cible}`)}>
						Ouvrir la fiche du tiers cible
					</a>
				</p>
			</div>
			<AvertissementsTiers
				avertissements={r.avertissements}
				typesIdentifiants={null}
				{cabinet}
				{dossier}
			/>
		{/if}
		<button type="button" class="bouton bouton-secondaire" onclick={autreFusion}>
			Faire une autre fusion
		</button>
	{:else if vueFusion.phase === 'confirmation' && cible !== null}
		<div class="message message-avertissement" role="alert">
			<p id="titre-confirmation-fusion" tabindex="-1" bind:this={titreConfirmation}>
				<strong>Confirmer la fusion.</strong>
			</p>
			<ul>
				<li>
					Tiers source (archivé, puis lu comme la cible) : <bdi>{fiche.nom}</bdi>
					(<span class="mono">{fiche.code}</span>).
				</li>
				<li>
					Tiers cible : <bdi>{cible.nom}</bdi> (<span class="mono">{cible.code}</span>), {libelleTypeTiers(
						cible.type
					)}, compte <span class="mono">{cible.compte_collectif}</span>.
				</li>
				<li>Motif : <bdi>{motif.trim()}</bdi></li>
			</ul>
			<p>
				Les écritures déjà validées ne sont pas réécrites. La fusion se défait par une rupture
				(refusée si un lettrage depuis la fusion associe des lignes des deux tiers), jamais par une
				suppression. Le serveur contrôle les conditions et vous demande de vous ré-authentifier si
				besoin.
			</p>
		</div>
		<div class="barre-actions">
			<button type="button" class="bouton" disabled={vueFusion.enCours} onclick={lancerFusion}>
				Fusionner définitivement dans ce tiers cible
			</button>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={vueFusion.enCours}
				onclick={modifierFusion}
			>
				Modifier
			</button>
		</div>
	{:else}
		<form onsubmit={continuerFusion} novalidate>
			<p>Fusionner <bdi>{fiche.nom}</bdi> (<span class="mono">{fiche.code}</span>) dans :</p>
			{#if !candidatsDemandes}
				<button type="button" class="bouton bouton-secondaire" onclick={chercherCibles}>
					Choisir le tiers cible
				</button>
			{:else}
				<div class="champ">
					<label for="fusion-recherche">Chercher parmi les tiers chargés (code ou nom)</label>
					<input id="fusion-recherche" type="search" autocomplete="off" bind:value={recherche} />
					<span class="aide">
						Sont proposés les tiers actifs de même type et de même compte collectif. L’API ne
						cherche pas : la recherche porte sur les {liste.tiers.length} tiers chargés.
					</span>
				</div>
				{#if liste.erreur}
					<div class="message message-erreur" role="alert">
						<p>Les tiers n’ont pas pu être chargés. Réessayez.</p>
					</div>
				{/if}
				<div class="champ">
					<label for="fusion-cible">Tiers cible</label>
					<select
						id="fusion-cible"
						required
						aria-describedby={tente && cible === null ? 'fusion-cible-erreur' : undefined}
						aria-invalid={tente && cible === null}
						bind:value={cibleId}
					>
						<option value="">Choisir…</option>
						{#each candidats as t (t.id)}
							<option value={t.id}>{t.code} — {t.nom}</option>
						{/each}
					</select>
					{#if tente && cible === null}
						<span id="fusion-cible-erreur" class="erreur-champ" role="alert">
							Choisissez le tiers cible.
						</span>
					{/if}
				</div>
				{#if liste.suite !== null}
					<button
						type="button"
						class="bouton bouton-secondaire"
						disabled={liste.enCours}
						onclick={() => chargeur.charger()}
					>
						{liste.enCours ? 'Chargement…' : 'Charger les tiers suivants'}
					</button>
				{:else if liste.enCours}
					<p class="aide" role="status">Chargement des tiers…</p>
				{:else if candidats.length === 0}
					<p class="aide">Aucun tiers actif de même type et de même compte collectif.</p>
				{/if}
				<div class="champ">
					<label for="fusion-motif">Motif de la fusion</label>
					<input
						id="fusion-motif"
						type="text"
						autocomplete="off"
						required
						maxlength={BORNES.motif}
						aria-describedby={problemeMotif ? 'fusion-motif-erreur' : undefined}
						aria-invalid={problemeMotif !== null}
						bind:value={motif}
					/>
					{#if problemeMotif}
						<span id="fusion-motif-erreur" class="erreur-champ" role="alert">
							{messageProbleme(problemeMotif)}
						</span>
					{/if}
				</div>
				<button type="submit" class="bouton">Continuer</button>
			{/if}
		</form>
	{/if}
</section>

<section aria-labelledby="titre-rupture">
	<h2 id="titre-rupture" tabindex="-1">Rompre la fusion de ce tiers</h2>
	<p class="aide">{traduire('tiers.fusion.rupture_explication')}</p>

	<MessagesAction
		vue={vueRupture}
		contexte="rupture"
		echec="La rupture n’a pas été faite."
		reauthAnnulee={traduire('tiers.fusion.reauth_annulee')}
		incertaine={traduire('tiers.fusion.incertaine')}
		bind:zone={zoneRupture}
	/>

	{#if vueRupture.phase === 'fait'}
		{#if vueRupture.resultat}
			<div class="message message-succes" role="status">
				<p>{traduire('tiers.fusion.rupture_faite')}</p>
			</div>
		{/if}
		<button type="button" class="bouton bouton-secondaire" onclick={fermerRupture}> Fermer </button>
	{:else if vueRupture.phase === 'confirmation'}
		<div class="message message-avertissement" role="alert">
			<p id="rupture-confirmation" tabindex="-1">
				<strong>Confirmer la rupture de la fusion de ce tiers.</strong>
			</p>
			<p>{traduire('tiers.fusion.rupture_effets')}</p>
			<p>Motif : <bdi>{motifRupture.trim()}</bdi></p>
		</div>
		<div class="barre-actions">
			<button type="button" class="bouton" disabled={vueRupture.enCours} onclick={lancerRupture}>
				Rompre la fusion
			</button>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={vueRupture.enCours}
				onclick={modifierRupture}
			>
				Modifier
			</button>
		</div>
	{:else}
		<form onsubmit={continuerRupture} novalidate>
			<div class="champ">
				<label for="rupture-motif">Motif de la rupture</label>
				<input
					id="rupture-motif"
					type="text"
					autocomplete="off"
					required
					maxlength={BORNES.motif}
					aria-describedby={problemeRupture ? 'rupture-motif-erreur' : undefined}
					aria-invalid={problemeRupture !== null}
					bind:value={motifRupture}
				/>
				{#if problemeRupture}
					<span id="rupture-motif-erreur" class="erreur-champ" role="alert">
						{messageProbleme(problemeRupture)}
					</span>
				{/if}
			</div>
			<button type="submit" class="bouton bouton-secondaire">Continuer</button>
		</form>
	{/if}
</section>

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}
</style>
