<!--
	Détail d'une proposition de la file de validation (L4, PR 16b) : image rasterisée de la pièce à
	côté de l'écriture proposée, niveau de confiance et ses raisons, alertes, doublons proposés et
	actions. Composant de **présentation** : l'état et les appels sont dans `FileValidation.svelte`.

	Tout ce qui vient d'un document ou du modèle (libellé, codes inconnus) est du **texte** : aucun
	injection de HTML, et `dir="auto"` + `texte-externe` (isolation bidirectionnelle) sur chaque champ de texte
	venu de l'extérieur, pour qu'un texte de droite à gauche ne réordonne pas le reste de la page.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { tick } from 'svelte';
	import type { Brouillon } from '#lib/api/brouillard.ts';
	import type { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		adresseImage,
		MOTIF_ACTION_MAX,
		MOTIF_DECISION_MAX,
		type DecisionPaire,
		type Doublon,
		type PageImage,
		type Proposition
	} from '#lib/api/file-validation.ts';
	import { lireUuid, type Uuid } from '#lib/api/types.ts';
	import { afficherDate } from '#lib/dates.ts';
	import {
		classeNiveau,
		libelleAlerte,
		libelleDecision,
		libelleEtatPiece,
		libelleMotifDoublon,
		libelleMotifIneligibilite,
		libelleNiveau,
		libelleOrigine,
		libelleProposition,
		libelleRaison,
		motifDecisionAdmis
	} from '#lib/file-validation.ts';
	import { formaterMontant } from '#lib/montants.ts';
	import type { Regional } from '#lib/regional.ts';
	import MessageErreur from '../MessageErreur.svelte';
	import MessageMetier from '../MessageMetier.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		courante: Proposition;
		brouillon: Brouillon | null;
		erreurBrouillon: ErreurApi | null;
		pages: PageImage[] | null;
		erreurPages: ErreurApi | null;
		doublons: Doublon[] | null;
		erreurDoublons: ErreurApi | null;
		numeroPage: number;
		/** Saisie, correction, décision de doublon (administrateur, valideur, collaborateur). */
		peutAgir: boolean;
		/** Validation : administrateur ou valideur seulement (le serveur décide aussi). */
		peutValider: boolean;
		enCours: boolean;
		motif: string;
		surPage: (numero: number) => void;
		surValider: () => void;
		surDecision: (d: Doublon, decision: DecisionPaire, conservee?: Uuid) => void;
		surMotif: (texte: string) => void;
		/** Confirmation du rejet ouverte : état du parent, qui suspend alors les raccourcis de la file. */
		rejetOuvert: boolean;
		surRejetOuvert: (ouvert: boolean) => void;
		/** Rejet confirmé avec son motif ; la proposition disparaît de la file si le serveur l'accepte. */
		surRejeter: (motif: string) => void;
	}

	let {
		cabinet,
		dossier,
		regional,
		courante,
		brouillon,
		erreurBrouillon,
		pages,
		erreurPages,
		doublons,
		erreurDoublons,
		numeroPage,
		peutAgir,
		peutValider,
		enCours,
		motif,
		surPage,
		surValider,
		surDecision,
		surMotif,
		rejetOuvert,
		surRejetOuvert,
		surRejeter
	}: Props = $props();

	const pageCourante = $derived(pages?.find((p) => p.page === numeroPage) ?? null);
	const piece = $derived(courante.piece === null ? null : lireUuid(courante.piece));
	const motifOk = $derived(motifDecisionAdmis(motif));
	const enAttente = $derived((doublons ?? []).filter((d) => d.decision === null));
	/** Adresse d'image qui a échoué : une autre page ou une autre pièce se réessaie. */
	let imageEnEchec = $state<string | null>(null);
	const adresse = $derived(
		piece === null ? null : adresseImage(cabinet, dossier, piece, numeroPage)
	);
	/** Fusion en attente d'une seconde confirmation (elle est définitive). */
	let fusion = $state<{ d: Doublon; conservee: Uuid } | null>(null);

	function confirmerFusion(): void {
		const f = fusion;
		fusion = null;
		if (f !== null) surDecision(f.d, 'fusion', f.conservee);
	}

	/** Rejet : confirmation explicite avec motif (le brouillon est supprimé). */
	let motifRejet = $state('');
	const motifRejetOk = $derived(motifDecisionAdmis(motifRejet));

	async function ouvrirRejet(): Promise<void> {
		surRejetOuvert(true);
		await tick();
		document.getElementById('motif-rejet')?.focus();
	}

	async function annulerRejet(): Promise<void> {
		surRejetOuvert(false);
		motifRejet = '';
		await tick();
		document.getElementById('bouton-rejeter')?.focus();
	}

	const sens = (s: string): string => (s === 'debit' ? 'Débit' : 'Crédit');
</script>

<div class="cote-a-cote">
	<div class="visionneuse">
		<h2>Pièce</h2>
		{#if courante.piece === null}
			<p>Cette proposition n’a pas de pièce.</p>
		{:else if erreurPages}
			<MessageErreur erreur={erreurPages} contexte="Les images n’ont pas pu être chargées." />
		{:else if pages === null}
			<p role="status">Chargement des images…</p>
		{:else if pageCourante === null || adresse === null}
			<p>
				Aucune image rasterisée n’est disponible pour cette pièce (document texte, pièce non
				analysée ou images purgées).
			</p>
		{:else}
			<div class="pagination" role="group" aria-label="Pages de la pièce">
				<button
					type="button"
					class="bouton bouton-secondaire"
					onclick={() => surPage(numeroPage - 1)}
					disabled={numeroPage <= 1}
				>
					Page précédente
				</button>
				<span role="status">Page {numeroPage} sur {pages.length}</span>
				<button
					type="button"
					class="bouton bouton-secondaire"
					onclick={() => surPage(numeroPage + 1)}
					disabled={numeroPage >= pages.length}
				>
					Page suivante
				</button>
			</div>
			{#if imageEnEchec === adresse}
				<p class="message message-erreur" role="alert">
					Cette image n’a pas pu être affichée (absente, altérée ou accès refusé).
				</p>
			{:else}
				<img
					class="page"
					src={adresse}
					alt={`Page ${numeroPage} de la pièce`}
					width={pageCourante.largeur}
					height={pageCourante.hauteur}
					onerror={() => (imageEnEchec = adresse)}
				/>
			{/if}
		{/if}
	</div>

	<div class="ecriture">
		<h2>Écriture proposée</h2>
		{#if erreurBrouillon}
			<MessageMetier erreur={erreurBrouillon} contexte="L’écriture n’a pas pu être chargée." />
		{:else if brouillon === null}
			<p role="status">Chargement de l’écriture…</p>
		{:else}
			<p>
				<strong class="texte-externe" dir="auto">{brouillon.libelle}</strong><br />
				<span class="detail">
					{afficherDate(brouillon.date, regional)} · journal
					<span class="texte-externe" dir="auto">{brouillon.journal}</span>
				</span>
			</p>
			<table>
				<caption class="visuellement-cache">Lignes de l’écriture proposée</caption>
				<thead>
					<tr>
						<th scope="col">Compte</th>
						<th scope="col">Sens</th>
						<th scope="col" class="num">Montant</th>
					</tr>
				</thead>
				<tbody>
					{#each brouillon.lignes as l (l.position)}
						<tr>
							<td class="mono">{l.compte}</td>
							<td>{sens(l.sens)}</td>
							<td class="num">{formaterMontant(l.montant, regional)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}

		<h2>Confiance</h2>
		<p>
			Niveau :
			<span class={`badge niveau-${classeNiveau(courante.niveau)}`}>
				{libelleNiveau(courante.niveau)}
			</span>
			{#if courante.origine_imputation !== null}
				<span class="detail">
					· imputation d’après :
					<span class="texte-externe" dir="auto">
						{libelleOrigine(courante.origine_imputation)}
					</span>
				</span>
			{/if}
		</p>
		{#if courante.raisons.length > 0}
			<p class="titre-liste" id="titre-raisons">Raisons</p>
			<ul aria-labelledby="titre-raisons">
				{#each courante.raisons as r (r)}
					<li class="texte-externe" dir="auto">{libelleRaison(r)}</li>
				{/each}
			</ul>
		{/if}
		{#if courante.alertes.length > 0}
			<p class="titre-liste" id="titre-alertes">Alertes</p>
			<ul aria-labelledby="titre-alertes" class="alertes">
				{#each courante.alertes as a (a)}
					<li class="texte-externe" dir="auto">{libelleAlerte(a)}</li>
				{/each}
			</ul>
		{/if}
		{#if courante.etat_piece !== null}
			<p class="detail">
				Pièce : <span class="texte-externe" dir="auto">
					{libelleEtatPiece(courante.etat_piece)}
				</span>
			</p>
		{/if}
		{#if !courante.eligible_lot && courante.motifs_ineligibilite.length > 0}
			<details>
				<summary>Pourquoi pas dans le lot des « élevés » ?</summary>
				<ul>
					{#each courante.motifs_ineligibilite as m (m)}
						<li class="texte-externe" dir="auto">{libelleMotifIneligibilite(m)}</li>
					{/each}
				</ul>
			</details>
		{/if}

		<h2>Doublons proposés</h2>
		{#if courante.piece === null}
			<p>Aucun.</p>
		{:else if erreurDoublons}
			<MessageErreur erreur={erreurDoublons} contexte="Les doublons n’ont pas pu être chargés." />
		{:else if doublons === null}
			<p role="status">Chargement…</p>
		{:else if doublons.length === 0}
			<p>Aucun.</p>
		{:else}
			<ul class="doublons">
				{#each doublons as d (`${d.autre}-${d.couche}`)}
					<li>
						<p>
							{libelleProposition(d.proposition)} avec une autre pièce du dossier
							<span class="detail">
								(couche {d.couche} :
								<span class="texte-externe" dir="auto">{libelleMotifDoublon(d.motif)}</span>)
							</span>
						</p>
						{#if d.decision !== null}
							<p><strong>{libelleDecision(d.decision.decision)}</strong></p>
						{:else if peutAgir}
							<div class="actions" role="group" aria-label="Décision sur ce doublon">
								{#if d.proposition === 'fusion' && piece !== null}
									<button
										type="button"
										class="bouton"
										disabled={!motifOk || enCours}
										onclick={() => (fusion = { d, conservee: piece })}
									>
										Fusionner (garder cette pièce)
									</button>
									<button
										type="button"
										class="bouton"
										disabled={!motifOk || enCours}
										onclick={() => (fusion = { d, conservee: d.autre })}
									>
										Fusionner (garder l’autre pièce)
									</button>
								{:else if d.proposition === 'lien'}
									<button
										type="button"
										class="bouton"
										disabled={!motifOk || enCours}
										onclick={() => surDecision(d, 'lien')}
									>
										Confirmer le lien
									</button>
								{/if}
								<button
									type="button"
									class="bouton bouton-secondaire"
									disabled={!motifOk || enCours}
									onclick={() => surDecision(d, 'distinct')}
								>
									Refuser : documents distincts
								</button>
							</div>
						{/if}
					</li>
				{/each}
			</ul>
			{#if fusion !== null}
				<div
					class="message message-avertissement"
					role="alertdialog"
					aria-labelledby="titre-fusion"
				>
					<p id="titre-fusion">
						<strong>La fusion est définitive.</strong> L’autre pièce est jointe à l’écriture de la pièce
						conservée et ne peut plus être fusionnée ailleurs. Confirmer la fusion ?
					</p>
					<p class="actions">
						<button type="button" class="bouton" disabled={enCours} onclick={confirmerFusion}>
							Oui, fusionner définitivement
						</button>
						<button type="button" class="bouton bouton-secondaire" onclick={() => (fusion = null)}>
							Annuler
						</button>
					</p>
				</div>
			{/if}
			{#if peutAgir && enAttente.length > 0}
				<div class="champ">
					<label for="motif-doublon">Motif de la décision (obligatoire)</label>
					<input
						id="motif-doublon"
						type="text"
						autocomplete="off"
						maxlength={MOTIF_DECISION_MAX}
						value={motif}
						oninput={(e) => surMotif(e.currentTarget.value)}
					/>
				</div>
			{/if}
		{/if}

		<div class="actions" role="group" aria-label="Actions sur la proposition">
			{#if peutValider}
				<button
					type="button"
					class="bouton"
					disabled={brouillon === null || enCours}
					onclick={surValider}
				>
					Valider l’écriture
				</button>
			{:else if peutAgir}
				<p class="detail">La validation est faite par un valideur.</p>
			{/if}
			{#if peutAgir}
				<a
					class="bouton bouton-secondaire"
					href={resolve(
						`saisie/?cabinet=${cabinet}&dossier=${dossier}&brouillon=${courante.brouillon}`
					)}
				>
					Corriger
				</a>
				<button
					type="button"
					id="bouton-rejeter"
					class="bouton bouton-secondaire"
					aria-expanded={rejetOuvert}
					aria-controls="confirmation-rejet"
					disabled={enCours || brouillon === null}
					onclick={ouvrirRejet}
				>
					Rejeter…
				</button>
			{/if}
		</div>
		{#if peutAgir}
			<p class="detail">
				Pour retraiter la pièce, rejetez d’abord la proposition : la pièce revient alors au
				traitement manuel et l’écran propose de la retraiter.
			</p>
		{/if}
		{#if peutAgir && rejetOuvert}
			<div
				class="message message-avertissement"
				role="alertdialog"
				id="confirmation-rejet"
				aria-labelledby="titre-rejet"
			>
				<p id="titre-rejet">
					<strong>Rejeter cette proposition ?</strong> Le brouillon proposé est supprimé et la pièce est
					renvoyée au traitement manuel. Le rejet et son motif sont conservés.
				</p>
				<div class="champ">
					<label for="motif-rejet">Motif du rejet (obligatoire)</label>
					<input
						id="motif-rejet"
						type="text"
						autocomplete="off"
						maxlength={MOTIF_ACTION_MAX}
						bind:value={motifRejet}
					/>
				</div>
				<p class="actions">
					<button
						type="button"
						class="bouton"
						disabled={!motifRejetOk || enCours || brouillon === null}
						onclick={() => surRejeter(motifRejet.trim())}
					>
						Confirmer le rejet
					</button>
					<button type="button" class="bouton bouton-secondaire" onclick={annulerRejet}>
						Annuler
					</button>
				</p>
			</div>
		{/if}
	</div>
</div>

<style>
	.cote-a-cote {
		display: grid;
		gap: var(--espace-4);
		grid-template-columns: 1fr;
	}

	@media (min-width: 80rem) {
		.cote-a-cote {
			grid-template-columns: 1fr 1fr;
			align-items: start;
		}
	}

	.page {
		max-width: 100%;
		height: auto;
		border: 1px solid var(--couleur-separateur);
		background: #fff;
	}

	.pagination,
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--espace-2);
		margin-bottom: var(--espace-2);
	}

	.badge {
		display: inline-block;
		border: 1px solid currentColor;
		border-radius: var(--rayon);
		padding: 0 var(--espace-2);
		font-size: var(--taille-petite);
	}

	.niveau-faible {
		color: var(--couleur-erreur);
	}

	.num {
		text-align: right;
		font-variant-numeric: tabular-nums;
	}

	.titre-liste {
		margin-bottom: 0;
		font-weight: 600;
	}

	.texte-externe {
		unicode-bidi: isolate;
		overflow-wrap: anywhere;
	}

	.doublons {
		list-style: none;
		padding: 0;
	}
</style>
